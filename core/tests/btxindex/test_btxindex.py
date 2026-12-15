"""BTX index quorum (A2, 17.11.2026): ground truth from regtest btxd, the shared vectors, the
transaction parser's edges and the Esplora reader against local fake indexes."""

from __future__ import annotations

from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import replace
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import sys
import threading
from typing import Any

import pytest

from btx_swap.btxindex.esplora import MAX_BODY, EsploraIndex, check_lock
from btx_swap.btxindex.proof import branch_root, header_hash, in_block, make_branch
from btx_swap.btxindex.quorum import LockRequest, Observation, Unavailable, decide
from btx_swap.btxindex.tx import parse_tx, sha256d
from btx_swap.protocol import ProtocolError

HERE = Path(__file__).resolve().parent
FIX = json.loads((HERE / "regtest_fixture.json").read_text())
VEC = json.loads((HERE / "vectors.json").read_text())
PAY = FIX["payments"][0]
AUTH_URL = "https://user:pw@api.example.org"  # pragma: allowlist secret


# ---------- ground truth: btxd's own txids, block hash and merkle root ----------
def test_fixture_is_regtest_btxd() -> None:
    assert FIX["chain"] == "regtest" and "BTX" in FIX["source"]


@pytest.mark.parametrize("pay", FIX["payments"], ids=lambda p: str(p["position"]))
def test_txid_and_output_match_btxd(pay: dict[str, Any]) -> None:
    tx = parse_tx(bytes.fromhex(pay["hex"]))
    assert pay["has_witness"]  # P2MR spends carry a PQ witness: the stripped form is tested
    assert tx.txid == pay["txid"]
    out = tx.outputs[pay["vout"]]
    assert (out.script.hex(), out.value) == (pay["script_hex"], pay["value"])


def test_header_hash_and_root_match_btxd() -> None:
    header = bytes.fromhex(FIX["header_hex"])
    assert header_hash(header) == FIX["block_hash"]
    assert header[36:68][::-1].hex() == FIX["merkle_root"]


@pytest.mark.parametrize("pos", range(len(FIX["block_txids"])))
def test_every_position_proves_into_the_btxd_header(pos: int) -> None:
    txids, header = FIX["block_txids"], bytes.fromhex(FIX["header_hex"])
    branch = make_branch(txids, pos)
    assert in_block(txids[pos], branch, pos, header)
    other = (pos + 1) % len(txids)
    assert not in_block(txids[other], branch, pos, header)
    if pos ^ 1 < len(txids):
        assert not in_block(txids[pos], branch, pos ^ 1, header)


def test_branch_position_out_of_range() -> None:
    branch = make_branch(FIX["block_txids"], 0)
    with pytest.raises(ProtocolError, match="INDEX_MERKLE_FORMAT"):
        branch_root(FIX["block_txids"][0], branch, 2 ** len(branch))
    with pytest.raises(ProtocolError, match="INDEX_HEADER_FORMAT"):
        header_hash(bytes(80))


# ---------- the shared, language-neutral vectors ----------
def _resolve(value: Any) -> Any:
    if isinstance(value, str) and value.startswith("@"):
        return VEC["blobs"][value[1:]]
    return value


def _answer(a: dict[str, Any]) -> Observation | Unavailable:
    if "unavailable" in a:
        return Unavailable(a["operator"], a["unavailable"])
    fields = (
        "tip_height",
        "tx_hex",
        "status",
        "outspend",
        "merkle",
        "header_hex",
        "hash_at_height",
    )
    return Observation(a["operator"], **{k: _resolve(a.get(k)) for k in fields})


def test_vectors_are_current() -> None:
    sys.path.insert(0, str(HERE.parents[1] / "tools"))
    import btxindex_vectors

    assert btxindex_vectors.build() == VEC


@pytest.mark.parametrize("case", VEC["cases"], ids=lambda c: c["name"])
def test_vector(case: dict[str, Any]) -> None:
    req = LockRequest(**case["request"])
    answers = [_answer(a) for a in case["answers"]]
    expect = case["expect"]
    if "error" in expect:
        with pytest.raises(ProtocolError, match=expect["error"]):
            decide(req, answers, case["quorum"])
        return
    v = decide(req, answers, case["quorum"])
    assert (v.ok, v.code) == (expect["ok"], expect["code"])
    if "depth" in expect:
        assert v.depth == expect["depth"]
    if v.ok:
        assert v.block_hash == FIX["block_hash"] and v.height == FIX["block_height"]


def test_vectors_cover_every_verdict() -> None:
    codes = {c["expect"].get("code") for c in VEC["cases"]}
    assert codes >= {
        "LOCK_OK",
        "LOCK_QUORUM",
        "LOCK_TOO_SHALLOW",
        "LOCK_INDEX_INVALID",
        "LOCK_DISAGREE",
        "LOCK_NOT_CONFIRMED",
        "LOCK_UNAVAILABLE",
        "LOCK_WRONG_OUTPUT",
        "LOCK_SPENT",
        "LOCK_UNPROVEN",
    }


@pytest.mark.parametrize(
    "change",
    [
        {"txid": "AB" * 32},
        {"txid": "ab" * 31},
        {"vout": -1},
        {"script_hex": ""},
        {"script_hex": "0g"},
        {"min_value": 0},
        {"min_depth": 0},
        {"min_depth": True},
    ],
)
def test_request_is_checked(change: dict[str, Any]) -> None:
    base = {
        "txid": PAY["txid"],
        "vout": PAY["vout"],
        "script_hex": PAY["script_hex"],
        "min_value": PAY["value"],
        "min_depth": 1,
    }
    with pytest.raises(ProtocolError, match="INDEX_REQUEST"):
        LockRequest(**dict(base, **change))


# ---------- transaction format edges ----------
def _cs(n: int) -> bytes:
    return bytes([n])


def _tx(flags: int = 0, *, value: int = 5000, bundle: bytes = b"", n_in: int = 1) -> bytes:
    vin = _cs(n_in) + (bytes(32) + bytes(4) + _cs(0) + b"\xff" * 4) * n_in
    vout = _cs(1) + value.to_bytes(8, "little", signed=True) + _cs(2) + b"\x51\x51"
    wit = (_cs(1) + _cs(3) + b"abc") * n_in if flags & 1 else b""
    head = b"\x02\x00\x00\x00" + (b"\x00" + bytes([flags]) if flags else b"")
    return head + vin + vout + wit + bundle + bytes(4)


def test_shielded_bundle_is_part_of_the_txid() -> None:
    raw = _tx(3, bundle=b"BUNDLE")
    tx = parse_tx(raw)
    vin_vout = _tx()[4:-4]
    assert (
        tx.txid
        == sha256d(b"\x02\x00\x00\x00" + b"\x00\x02" + vin_vout + b"BUNDLE" + bytes(4))[::-1].hex()
    )
    assert parse_tx(_tx(2, bundle=b"B")).txid != parse_tx(_tx(2, bundle=b"C")).txid
    assert parse_tx(_tx(1)).txid == parse_tx(_tx()).txid  # the witness is not


@pytest.mark.parametrize(
    "raw",
    [
        b"",
        _tx()[:-1],  # truncated
        _tx() + b"\x00",  # trailing byte without a bundle flag
        _tx(2),  # bundle flag without a bundle
        _tx(4),  # unknown flag
        _tx(n_in=0),  # no input
        _tx(value=-1),
        _tx()[:4] + b"\xfd\x01\x00" + _tx()[5:],  # non-canonical input count
    ],
)
def test_malformed_transactions(raw: bytes) -> None:
    with pytest.raises(ProtocolError, match="INDEX_TX_FORMAT"):
        parse_tx(raw)


def test_64_byte_transaction_is_refused() -> None:
    vin = b"\x01" + bytes(36) + b"\x00" + b"\xff" * 4
    raw = b"\x02\x00\x00\x00" + vin + b"\x01" + (5).to_bytes(8, "little") + b"\x04" + b"\x51" * 4
    raw += bytes(4)
    assert len(raw) == 64 and parse_tx(raw).stripped_size == 64
    req = LockRequest(parse_tx(raw).txid, 0, "51515151", 1, 1)
    vote = decide(req, [Observation("a", 5, raw.hex()), Observation("b", 5, None)]).votes[0]
    assert (vote.outcome, vote.detail) == ("INVALID", "64-byte tx")


# ---------- Esplora reader against local fake indexes ----------
def _honest_routes() -> dict[str, tuple[int, str]]:
    txid, pos = PAY["txid"], PAY["position"]
    block, height = FIX["block_hash"], FIX["block_height"]
    return {
        f"/tx/{txid}/hex": (200, PAY["hex"]),
        f"/tx/{txid}/status": (
            200,
            json.dumps(
                {"confirmed": True, "block_height": height, "block_hash": block, "block_time": 1}
            ),
        ),
        f"/tx/{txid}/outspend/{PAY['vout']}": (200, json.dumps({"spent": False})),
        f"/tx/{txid}/merkle-proof": (
            200,
            json.dumps(
                {"block_height": height, "merkle": make_branch(FIX["block_txids"], pos), "pos": pos}
            ),
        ),
        f"/block/{block}/header": (200, FIX["header_hex"]),
        f"/block-height/{height}": (200, block),
        "/blocks/tip/height": (200, str(FIX["tip_height"])),
    }


@contextmanager
def fake_index(routes: dict[str, tuple[int, str]]) -> Iterator[tuple[str, list[str]]]:
    seen: list[str] = []

    class H(BaseHTTPRequestHandler):
        def do_GET(self) -> None:  # noqa: N802
            seen.append(self.path)
            code, body = routes.get(self.path, (404, "Transaction not found"))
            data = body.encode()
            self.send_response(code)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args: Any) -> None:
            pass

    srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    try:
        yield f"http://127.0.0.1:{srv.server_address[1]}", seen
    finally:
        srv.shutdown()
        srv.server_close()


def _req(min_depth: int = 1) -> LockRequest:
    return LockRequest(PAY["txid"], PAY["vout"], PAY["script_hex"], PAY["value"], min_depth)


def _ix(url: str, op: str) -> EsploraIndex:
    return EsploraIndex(url, op, lab_loopback=True, timeout=5)


def test_two_honest_indexes_confirm() -> None:
    with fake_index(_honest_routes()) as (u1, seen), fake_index(_honest_routes()) as (u2, _):
        v = check_lock([_ix(u1, "a"), _ix(u2, "b")], _req(3))
    assert (v.ok, v.code, v.depth) == (True, "LOCK_OK", 3)
    assert seen[-1] == "/blocks/tip/height"  # the tip is read last


def test_rate_limited_index_is_unavailable_not_a_no() -> None:
    busy = {k: (429, "slow down") for k in _honest_routes()}
    with fake_index(_honest_routes()) as (u1, _), fake_index(busy) as (u2, _):
        v = check_lock([_ix(u1, "a"), _ix(u2, "b")], _req())
    assert v.code == "LOCK_QUORUM"
    assert v.votes[1].outcome == "UNAVAILABLE" and v.votes[1].detail == "HTTP 429"


def test_index_that_hides_the_lock_blocks_but_cannot_confirm() -> None:
    hiding = {"/blocks/tip/height": (200, str(FIX["tip_height"]))}
    with fake_index(_honest_routes()) as (u1, _), fake_index(hiding) as (u2, _):
        v = check_lock([_ix(u1, "a"), _ix(u2, "b")], _req())
    assert v.code == "LOCK_DISAGREE"


def test_index_serving_another_transaction_is_caught() -> None:
    liar = _honest_routes()
    liar[f"/tx/{PAY['txid']}/hex"] = (200, FIX["payments"][1]["hex"])
    with fake_index(_honest_routes()) as (u1, _), fake_index(liar) as (u2, _):
        v = check_lock([_ix(u1, "a"), _ix(u2, "b")], _req())
    assert v.code == "LOCK_INDEX_INVALID" and v.votes[1].detail == "txid"


@pytest.mark.parametrize(
    ("path_key", "body", "reason"),
    [("status", "not json", "not json"), ("hex", "x" * (MAX_BODY + 1), "body too large")],
)
def test_broken_bodies_are_unavailable(path_key: str, body: str, reason: str) -> None:
    routes = _honest_routes()
    routes[f"/tx/{PAY['txid']}/{path_key}"] = (200, body)
    with fake_index(routes) as (u, _):
        obs = _ix(u, "a").observe(PAY["txid"], PAY["vout"])
    assert obs == Unavailable("a", reason)


@pytest.mark.parametrize(
    ("url", "kwargs"),
    [
        ("http://api.example.org", {"allowed_hosts": ("example.org",)}),
        ("https://api.example.org", {"allowed_hosts": ("other.org",)}),
        ("https://api.example.org?key=1", {"allowed_hosts": ("example.org",)}),
        (AUTH_URL, {"allowed_hosts": ("example.org",)}),
        ("http://localhost:3000", {"lab_loopback": True}),
        ("https://127.0.0.1:3000", {"lab_loopback": True}),
    ],
)
def test_url_rules(url: str, kwargs: dict[str, Any]) -> None:
    with pytest.raises(ProtocolError, match="INDEX_URL"):
        EsploraIndex(url, "a", **kwargs)


def test_allowed_https_host_is_accepted() -> None:
    ix = EsploraIndex("https://api.example.org/api/", "a", ("example.org",))
    assert ix.endpoint == "https://api.example.org" and ix.operator == "a"


def test_bad_lookup_is_refused_before_any_request() -> None:
    ix = EsploraIndex("https://api.example.org", "a", ("example.org",))
    with pytest.raises(ProtocolError, match="INDEX_REQUEST"):
        ix.observe("../../x" + "0" * 57, 0)


def test_sha256d_reference() -> None:
    assert sha256d(b"") == hashlib.sha256(hashlib.sha256(b"").digest()).digest()


def _proofless_routes() -> dict[str, tuple[int, str]]:
    """Like the Byron Bay index on 17.11.2026: no /merkle-proof and no /header (404)."""
    routes = _honest_routes()
    del routes[f"/tx/{PAY['txid']}/merkle-proof"]
    del routes[f"/block/{FIX['block_hash']}/header"]
    return routes


def test_index_without_proofs_attests_but_cannot_prove_alone() -> None:
    with fake_index(_honest_routes()) as (u1, _), fake_index(_proofless_routes()) as (u2, _):
        v = check_lock([_ix(u1, "a"), _ix(u2, "b")], _req(3))
        obs = _ix(u2, "b").observe(PAY["txid"], PAY["vout"])
    assert (v.ok, v.code, v.depth) == (True, "LOCK_OK", 3)
    assert [(x.outcome, x.proven) for x in v.votes] == [("CONFIRMED", True), ("CONFIRMED", False)]
    assert isinstance(obs, Observation) and obs.merkle is None and obs.header_hex is None
    with fake_index(_proofless_routes()) as (u1, _), fake_index(_proofless_routes()) as (u2, _):
        v = check_lock([_ix(u1, "a"), _ix(u2, "b")], _req(3))
    assert v.code == "LOCK_UNPROVEN"


def test_verdict_reports_the_highest_tip() -> None:
    case = next(c for c in VEC["cases"] if c["name"] == "inflated tip does not deepen")
    v = decide(LockRequest(**case["request"]), [_answer(a) for a in case["answers"]], 2)
    assert v.code == "LOCK_TOO_SHALLOW" and v.depth == case["expect"]["depth"]
    assert v.tip_max == FIX["tip_height"] + 500  # the deadline rule must assume the worst
    down = next(c for c in VEC["cases"] if c["name"] == "all down")
    assert (
        decide(LockRequest(**down["request"]), [_answer(a) for a in down["answers"]]).tip_max
        is None
    )


def _with_merkle_height(value: Any) -> tuple[LockRequest, list[Observation | Unavailable]]:
    case = next(c for c in VEC["cases"] if c["name"] == "two honest operators")
    answers = [_answer(a) for a in case["answers"]]
    first = answers[0]
    assert isinstance(first, Observation) and isinstance(first.merkle, dict)
    answers[0] = replace(first, merkle={**first.merkle, "block_height": value})
    return LockRequest(**case["request"]), answers


@pytest.mark.parametrize("bad", [111.0, "111", True, None, 110, 112])
def test_merkle_height_must_be_a_strict_int(bad: Any) -> None:
    """19.11.2026, found by the Rust port's differential test: 111.0 passed as height 111."""
    v = decide(*_with_merkle_height(bad))
    assert v.code == "LOCK_INDEX_INVALID" and v.votes[0].detail == "merkle"


def test_merkle_height_control() -> None:
    assert decide(*_with_merkle_height(FIX["block_height"])).code == "LOCK_OK"
