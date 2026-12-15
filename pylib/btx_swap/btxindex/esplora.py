"""Read one BTX Esplora index for one lock (17.11.2026). No key, no wallet, read-only GETs.

HTTPS only, to hosts the caller allows, no proxy, a timeout and a body limit per request. The lab
may use plain HTTP to 127.0.0.1 (`lab_loopback=True`). Any error other than "not found" makes the
whole answer `Unavailable`; it never becomes a "no" (a busy index must not refuse a lock).

Endpoints (Blockstream Esplora REST API; the BTX fork's equality is checked live, not assumed):
  GET /tx/:txid/hex                -> raw transaction (404: not known)
  GET /tx/:txid/status             -> {"confirmed", "block_height", "block_hash"}
  GET /tx/:txid/outspend/:vout     -> {"spent", ...}
  GET /tx/:txid/merkle-proof       -> {"block_height", "merkle": [hex], "pos"} (404: no proofs)
  GET /block/:hash/header          -> header hex (404: no proofs)
  GET /block-height/:height        -> block hash text
  GET /blocks/tip/height           -> height text (read last, so the depth is not overstated by
                                      a block that arrived between the reads)
"""

from __future__ import annotations

from collections.abc import Sequence
import json
import ssl
from typing import Any
import urllib.error
import urllib.parse
import urllib.request

from btx_swap.btxindex.quorum import (
    HEX64,
    LockRequest,
    Observation,
    Unavailable,
    Verdict,
    decide,
)
from btx_swap.protocol import reject

USER_AGENT = "btx-index-check/0.1"  # generic, nothing about the user
MAX_BODY = 9_000_000  # hex of a 4 MB transaction plus slack


class _NotFound(Exception):
    pass


class _Failed(Exception):
    def __init__(self, reason: str) -> None:
        super().__init__(reason)
        self.reason = reason


class EsploraIndex:
    def __init__(
        self,
        base_url: str,
        operator: str,
        allowed_hosts: Sequence[str] = (),
        timeout: float = 20,
        *,
        lab_loopback: bool = False,
    ) -> None:
        parts = urllib.parse.urlsplit(base_url)
        host = (parts.hostname or "").lower()
        if parts.query or parts.fragment or parts.username or parts.password:
            reject("INDEX_URL")
        if lab_loopback:
            if parts.scheme != "http" or host != "127.0.0.1":
                reject("INDEX_URL")
        elif parts.scheme != "https" or not any(
            host == h or host.endswith("." + h) for h in allowed_hosts
        ):
            reject("INDEX_URL")
        if not operator:
            reject("INDEX_QUORUM_CONFIG")
        self.base = base_url.rstrip("/")
        self.operator, self.endpoint, self.timeout = operator, f"{parts.scheme}://{host}", timeout
        handlers: list[urllib.request.BaseHandler] = [urllib.request.ProxyHandler({})]
        if not lab_loopback:
            handlers.append(urllib.request.HTTPSHandler(context=ssl.create_default_context()))
        self.opener = urllib.request.build_opener(*handlers)

    def _get(self, path: str) -> str:
        req = urllib.request.Request(self.base + path, headers={"User-Agent": USER_AGENT})
        try:
            with self.opener.open(req, timeout=self.timeout) as resp:
                body: bytes = resp.read(MAX_BODY + 1)
        except urllib.error.HTTPError as e:
            if e.code == 404:
                raise _NotFound from None
            raise _Failed(f"HTTP {e.code}") from None
        except (urllib.error.URLError, OSError, ValueError):
            raise _Failed("unreachable") from None
        if len(body) > MAX_BODY:
            raise _Failed("body too large")
        try:
            return body.decode("ascii").strip()
        except UnicodeDecodeError:
            raise _Failed("not text") from None

    def _json(self, path: str) -> Any:
        try:
            return json.loads(self._get(path))
        except ValueError:
            raise _Failed("not json") from None

    def _int(self, path: str) -> int | None:
        text = self._get(path)
        return int(text) if text.isdigit() and len(text) <= 10 else None

    def observe(self, txid: str, vout: int) -> Observation | Unavailable:
        if not HEX64.fullmatch(txid) or type(vout) is not int or vout < 0:
            reject("INDEX_REQUEST")
        try:
            try:
                tx_hex: str | None = self._get(f"/tx/{txid}/hex")
            except _NotFound:
                return Observation(self.operator, self._int("/blocks/tip/height"))
            status = self._json(f"/tx/{txid}/status")
            outspend = self._json(f"/tx/{txid}/outspend/{vout}")
            merkle = header = at_height = None
            height = status.get("block_height") if isinstance(status, dict) else None
            block = status.get("block_hash") if isinstance(status, dict) else None
            confirmed = isinstance(status, dict) and status.get("confirmed") is True
            if (
                confirmed
                and type(height) is int
                and isinstance(block, str)
                and HEX64.fullmatch(block)
            ):
                try:  # optional: an index without proofs still attests the block (quorum.judge)
                    merkle = self._json(f"/tx/{txid}/merkle-proof")
                    header = self._get(f"/block/{block}/header")
                except _NotFound:
                    merkle = header = None
                at_height = self._get(f"/block-height/{height}")
            tip = self._int("/blocks/tip/height")
        except _NotFound:
            return Unavailable(self.operator, "not found mid-read")
        except _Failed as e:
            return Unavailable(self.operator, e.reason)
        return Observation(self.operator, tip, tx_hex, status, outspend, merkle, header, at_height)


def check_lock(indexes: Sequence[EsploraIndex], req: LockRequest, quorum: int = 2) -> Verdict:
    """Ask every index once, then decide. Only Verdict.ok allows the claim."""
    return decide(req, [ix.observe(req.txid, req.vout) for ix in indexes], quorum)
