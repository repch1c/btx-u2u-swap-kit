"""Rule 2 of the #706 comment (17.11.2026): a claim goes to every configured index, the txid is
computed locally, and one index's answer is never believed for another."""

from __future__ import annotations

from collections.abc import Callable, Iterator
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import threading
from typing import Any

import pytest

from btx_swap.btxindex.broadcast import broadcast
from btx_swap.btxindex.esplora import EsploraIndex
from btx_swap.protocol import ProtocolError

FIX = json.loads((Path(__file__).resolve().parent / "regtest_fixture.json").read_text())
RAW, TXID = FIX["payments"][0]["hex"], FIX["payments"][0]["txid"]
Reply = Callable[[str], tuple[int, str]]


@contextmanager
def poster(reply: Reply) -> Iterator[tuple[str, list[tuple[str, str]]]]:
    got: list[tuple[str, str]] = []

    class H(BaseHTTPRequestHandler):
        def do_POST(self) -> None:  # noqa: N802
            body = self.rfile.read(int(self.headers.get("Content-Length", "0"))).decode()
            got.append((self.path, body))
            code, text = reply(body)
            data = text.encode()
            self.send_response(code)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args: Any) -> None:
            pass

    srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    try:
        yield f"http://127.0.0.1:{srv.server_address[1]}", got
    finally:
        srv.shutdown()
        srv.server_close()


def ok(body: str) -> tuple[int, str]:
    return 200, TXID


def ix(url: str, op: str) -> EsploraIndex:
    return EsploraIndex(url, op, lab_loopback=True, timeout=5)


def test_goes_to_every_index_even_after_the_first_took_it() -> None:
    with poster(ok) as (u1, g1), poster(ok) as (u2, g2), poster(ok) as (u3, g3):
        b = broadcast([ix(u1, "a"), ix(u2, "b"), ix(u3, "c")], RAW)
    assert b.accepted and b.txid == TXID
    assert [r.outcome for r in b.results] == ["ACCEPTED"] * 3
    assert g1 == g2 == g3 == [("/tx", RAW)]


def test_one_index_down_is_enough_if_another_took_it() -> None:
    with poster(lambda _: (503, "busy")) as (u1, _), poster(ok) as (u2, _):
        b = broadcast([ix(u1, "a"), ix(u2, "b")], RAW)
    assert b.accepted
    assert [(r.outcome, r.detail) for r in b.results] == [
        ("UNAVAILABLE", "HTTP 503"),
        ("ACCEPTED", ""),
    ]


def test_already_known_counts_as_accepted() -> None:
    known = lambda _: (400, "sendrawtransaction RPC error: txn-already-in-mempool")  # noqa: E731
    with poster(known) as (u1, _), poster(lambda _: (400, "bad-txns")) as (u2, _):
        b = broadcast([ix(u1, "a"), ix(u2, "b")], RAW)
    assert b.accepted
    assert [r.outcome for r in b.results] == ["KNOWN", "REFUSED"]


def test_a_foreign_txid_is_not_believed() -> None:
    other = FIX["payments"][1]["txid"]
    with poster(lambda _: (200, other)) as (u1, _), poster(lambda _: (200, "ok")) as (u2, _):
        b = broadcast([ix(u1, "a"), ix(u2, "b")], RAW)
    assert not b.accepted
    assert [r.outcome for r in b.results] == ["WRONG_TXID", "REFUSED"]


def test_nobody_reachable() -> None:
    with poster(lambda _: (429, "slow")) as (u1, _):
        dead = ix("http://127.0.0.1:9", "b")
        b = broadcast([ix(u1, "a"), dead], RAW)
    assert not b.accepted
    assert [r.detail for r in b.results] == ["HTTP 429", "unreachable"]


@pytest.mark.parametrize("ops", [["a"], ["a", "a"]])
def test_needs_two_operators(ops: list[str]) -> None:
    with pytest.raises(ProtocolError, match="INDEX_QUORUM_CONFIG"):
        broadcast([ix("http://127.0.0.1:9", o) for o in ops], RAW)


@pytest.mark.parametrize("raw", ["", "0g", RAW.upper(), "00"])
def test_refuses_what_is_not_a_transaction(raw: str) -> None:
    with pytest.raises(ProtocolError, match="INDEX_TX_FORMAT"):
        broadcast([ix("http://127.0.0.1:9", "a"), ix("http://127.0.0.1:9", "b")], raw)
