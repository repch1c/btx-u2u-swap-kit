"""Lab helpers for the user-to-user swap demo: regtest btxd and bitcoind, RPC, processes, a small Esplora.

Taken unchanged from the BTX SwapNet lab (qual/regtest_eth.py, qual/lab_up.py, qual/btxindex_lab.py), only
the parts the demo uses. Regtest only, loopback only; every node must prove chain == regtest right after
start; only our own child processes are ever signalled.
"""
from __future__ import annotations

import base64
import datetime as _dt
import json
import socket
import subprocess
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

BTXD = ""      # set by the caller
BITCOIND = ""  # set by the caller

BTX_ARGS = [
    "-regtest=1", "-txindex=1", "-server=1", "-listen=1",
    "-dnsseed=0", "-fixedseeds=0", "-discover=0", "-listenonion=0",
    "-rpcbind=127.0.0.1", "-rpcallowip=127.0.0.1", "-printtoconsole=0",
    "-fallbackfee=0.0002", "-dandelion=0", "-autoshieldcoinbase=0",
    "-matmulvalidation=economic",
    "-regtestmatmulbindingheight=2147483647",
    "-regtestmatmulproductdigestheight=2147483647",
    "-regtestmatmulv4height=2147483647",
    "-regtestmatmulrequireproductpayload=0",
    "-modelnet=0",
]

# P2 13.11.2026: BTX >= 0.34.16 ignores bitcoin.conf (reads btx.conf), ships auto-update
# (-autoupdateseamless installs releases, plus telemetry) and a mining chain guard that adds
# a default peer mesh. A smoke test started with only a config file ran on MAINNET for ~3 min.
# These are forced on the command line whenever the build lists them (older builds would
# refuse an unknown option), and every node must prove chain == "regtest" right after start.
OFFLINE_IF_LISTED = [
    ("autoupdate", "-autoupdate=0"),
    ("autoupdatetelemetry", "-autoupdatetelemetry=0"),
    ("miningchainguard", "-miningchainguard=0"),
    ("miningchainguarddefaultmesh", "-miningchainguarddefaultmesh=0"),
    ("natpmp", "-natpmp=0"),
]


def offline_flags(binary: Path) -> list[str]:
    import re
    # 15.11.2026: one lab got an empty -help (two labs started at once) and its nodes ran without
    # -autoupdate=0/-natpmp=0/-swapnet=1. Fail closed: ask again, never start a node on an empty answer.
    out = ""
    for _ in range(5):
        out = subprocess.run([str(binary), "-help", "-help-debug"], capture_output=True,
                             text=True, timeout=60, stdin=subprocess.DEVNULL).stdout
        if re.search(r"^\s+-regtest\s*$", out, re.M):
            break
        time.sleep(2)
    else:
        raise RuntimeError(f"{binary} -help gave no usable option list - node not started")
    flags = [flag for name, flag in OFFLINE_IF_LISTED
             if re.search(r"^\s+-" + name + r"(=\S*)?\s*$", out, re.M)]
    # PR #630: SwapNet is off by default; the lab tests it, so switch it on where the build has it.
    if re.search(r"^\s+-swapnet(=\S*)?\s*$", out, re.M):
        flags.append("-swapnet=1")
    return flags


def free_port() -> int:
    """OS-assigned free loopback port (bind to 0 first, then release)."""
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


class Log:
    def __init__(self, path: Path):
        self.path = path
        self.fh = path.open("w")

    def __call__(self, msg: str):
        line = f"{_dt.datetime.now(_dt.timezone.utc).isoformat()} {msg}"
        print(line, flush=True)
        self.fh.write(line + "\n")
        self.fh.flush()

    def close(self):
        self.fh.close()


class BtxRPC:
    def __init__(self, port: int, datadir: Path):
        self.url = f"http://127.0.0.1:{port}"
        self.cookie = datadir / "regtest" / ".cookie"

    def __call__(self, method, *params, wallet: str | None = None):
        ck = self.cookie.read_text().strip()
        url = self.url + (f"/wallet/{wallet}" if wallet else "")
        body = json.dumps({"jsonrpc": "1.0", "id": "qual", "method": method,
                           "params": list(params)}).encode()
        req = urllib.request.Request(
            url, data=body,
            headers={"Content-Type": "application/json",
                     "Authorization": "Basic " + base64.b64encode(ck.encode()).decode()})
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        try:
            with opener.open(req, timeout=120) as resp:
                return json.loads(resp.read(), parse_float=str)["result"]
        except urllib.error.HTTPError as e:
            raise RpcError(json.loads(e.read()).get("error")) from None


class RpcError(Exception):
    def __init__(self, err):
        self.err = err
        super().__init__(str(err))


class Procs:
    def __init__(self, log: Log):
        self.log = log
        self.started: list[tuple[str, subprocess.Popen]] = []

    def spawn(self, name: str, argv: list[str], logfile: Path) -> subprocess.Popen:
        fh = logfile.open("w")
        p = subprocess.Popen([str(a) for a in argv], stdout=fh, stderr=subprocess.STDOUT)
        self.started.append((name, p))
        self.log(f"spawn {name} pid={p.pid}")
        return p

    def pids(self) -> dict:
        return {name: p.pid for name, p in self.started}

    def stop_all(self, stop_hooks: dict):
        # Graceful first (RPC stop where available). Processes without a graceful
        # hook (anvil) are terminated at once so teardown is prompt.
        for name, p in self.started:
            hook = stop_hooks.get(name)
            if hook:
                try:
                    hook()
                    self.log(f"stop-rpc {name} sent")
                except Exception as e:  # noqa: BLE001
                    self.log(f"stop-rpc {name} failed: {e}")
            elif p.poll() is None:
                p.terminate()
                self.log(f"terminate {name} sent")
        for name, p in reversed(self.started):
            try:
                p.wait(timeout=30)
                self.log(f"stopped {name} pid={p.pid} rc={p.returncode}")
            except subprocess.TimeoutExpired:
                p.terminate()
                try:
                    p.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    p.kill()
                self.log(f"killed {name} pid={p.pid}")


class BtxNode:
    def __init__(self, name: str, root: Path, procs: Procs, log: Log, connect_to: int | None = None,
                 extra_args: tuple[str, ...] = ()):
        self.name = name
        self.datadir = root / name
        self.datadir.mkdir(parents=True, exist_ok=False)
        for conf in ("bitcoin.conf", "btx.conf"):  # btx.conf: BTX >= 0.34.16
            (self.datadir / conf).write_text("regtest=1\n")
        self.rpcport = free_port()
        self.p2pport = free_port()
        self.rpc = BtxRPC(self.rpcport, self.datadir)
        self.procs = procs
        self.log = log
        argv = [BTXD, f"-datadir={self.datadir}", f"-rpcport={self.rpcport}",
                f"-port={self.p2pport}", "-bind=127.0.0.1", *BTX_ARGS,
                *offline_flags(Path(BTXD)), *extra_args]
        argv.append(f"-connect=127.0.0.1:{connect_to}" if connect_to is not None else "-connect=0")
        self.argv = argv  # kept for a lab restart (lab_up.py RESTART_<name>)
        self.proc = procs.spawn(name, argv, self.datadir / "btxd.log")
        self._await()
        chain = self.rpc("getblockchaininfo")["chain"]
        if chain != "regtest":  # fail closed at once: never stay on a public network
            self.proc.kill()
            raise RuntimeError(f"{name}: chain={chain!r}, not regtest - killed")

    def _await(self):
        logfile = self.datadir / "btxd.log"
        for _ in range(120):
            try:
                self.rpc("getblockcount")
                self.log(f"{self.name} rpc up port={self.rpcport} p2p={self.p2pport}")
                return
            except (RpcError, OSError, urllib.error.URLError):
                if self.proc.poll() is not None:  # btxd exited: no point waiting
                    break
                time.sleep(1)
        try:
            tail = "".join(logfile.read_text(errors="replace").splitlines(True)[-15:])
        except OSError:
            tail = "(no log)\n"
        state = "exited with code %s" % self.proc.returncode if self.proc.poll() is not None else "no RPC after 120 s"
        raise RuntimeError(
            f"{self.name} did not come up ({state}). See {logfile}. Last lines:\n{tail}"
            "Common causes: btxd built without modelnet (the kit passes -modelnet=0), "
            "or the Python that btxd embeds for SwapNet lacks the cryptography package.")

    def create_wallet(self, wname: str):
        self.rpc("createwallet", wname)
        self.wallet = wname

    def fund(self, blocks: int):
        addr = self.rpc("getnewaddress", "", "p2mr", wallet=self.wallet)
        self.rpc("generatetoaddress", blocks, addr)
        return addr


BTC_ARGS = ["-regtest=1", "-server=1", "-listen=0", "-connect=0", "-dnsseed=0", "-fixedseeds=0",
            "-discover=0", "-listenonion=0", "-natpmp=0", "-torcontrol=127.0.0.1:1",
            "-i2pacceptincoming=0", "-rpcbind=127.0.0.1", "-rpcallowip=127.0.0.1", "-txindex=1",
            "-fallbackfee=0.0002", "-printtoconsole=0"]



def bring_up_bitcoin(root: Path, procs, log) -> dict:
    """One regtest bitcoind (offline flags on the command line, chain checked) with a wallet
    for alice and one for bob, each with 50 mature BTC."""
    d = root / "bitcoind"
    d.mkdir()
    port = free_port()
    p = procs.spawn("bitcoind", [BITCOIND, f"-datadir={d}", f"-rpcport={port}", *BTC_ARGS], d / "out.log")
    rpc = BtxRPC(port, d)  # same cookie layout: <datadir>/regtest/.cookie
    for _ in range(60):
        try:
            rpc("getblockcount")
            break
        except Exception:  # noqa: BLE001
            time.sleep(1)
    if rpc("getblockchaininfo")["chain"] != "regtest":
        p.kill()
        raise RuntimeError("bitcoind is not on regtest - killed")
    out = {"url": f"http://127.0.0.1:{port}", "port": port, "datadir": str(d),
           "cookie": str(d / "regtest" / ".cookie"), "genesis": rpc("getblockhash", 0), "wallets": {}}
    for n in ("alice", "bob"):
        w = f"btc_{n}"
        rpc("createwallet", w)
        addr = rpc("getnewaddress", "", "bech32", wallet=w)
        rpc("generatetoaddress", 1, addr)
        out["wallets"][n] = w
    rpc("generatetoaddress", 100, rpc("getnewaddress", "", "bech32", wallet="btc_alice"))
    log(f"bitcoind up port={port} genesis={out['genesis']} balances "
        + str({n: rpc('getbalance', wallet=w) for n, w in out['wallets'].items()}))
    return out


class MiniEsplora:
    """Esplora subset over btxd RPC. mode switches what a lying or broken index does."""

    def __init__(self, rpc, make_branch, port=0, other_hex=None):
        self.rpc, self.make_branch, self.mode, self.other_hex = rpc, make_branch, "honest", other_hex
        self.snapshot = None  # path -> (code, body), frozen answers
        self.srv = self._serve(port)
        self.port = self.srv.server_address[1]

    def _serve(self, port):
        outer = self

        class H(BaseHTTPRequestHandler):
            def _send(self, code, text):
                data = text.encode()
                self.send_response(code)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def do_GET(self):  # noqa: N802
                self._send(*outer.get(self.path))

            def do_POST(self):  # noqa: N802
                body = self.rfile.read(int(self.headers.get("Content-Length", "0"))).decode()
                try:
                    self._send(200, outer.rpc("sendrawtransaction", body))
                except RpcError as e:
                    self._send(400, f"sendrawtransaction RPC error: {e}")

            def log_message(self, *a):
                pass

        srv = ThreadingHTTPServer(("127.0.0.1", port), H)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        return srv

    def stop(self):
        self.srv.shutdown()
        self.srv.server_close()

    def get(self, path):
        if self.snapshot is not None:
            return self.snapshot.get(path, (404, "Transaction not found"))
        if self.mode == "down":
            return 503, "down"
        try:
            code, body = self.honest(path)
        except RpcError:
            return 404, "not found"
        if self.mode == "noproof" and (path.endswith("/merkle-proof") or path.endswith("/header")):
            return 404, "not found"  # like the Byron Bay index on 17.11.2026
        if self.mode == "hide" and path.startswith("/tx/"):
            return 404, "Transaction not found"
        if self.mode == "other_tx" and path.endswith("/hex") and code == 200:
            return 200, self.other_hex
        if self.mode == "forge_merkle" and path.endswith("/merkle-proof") and code == 200:
            p = json.loads(body)
            if p["merkle"]:
                p["merkle"][0] = ("0" if p["merkle"][0][0] != "0" else "1") + p["merkle"][0][1:]
            return 200, json.dumps(p)
        if self.mode == "inflate_tip" and path == "/blocks/tip/height":
            return 200, str(int(body) + 1000)
        return code, body

    def honest(self, path):
        parts = path.strip("/").split("/")
        rpc = self.rpc
        if parts == ["blocks", "tip", "height"]:
            return 200, str(rpc("getblockcount"))
        if parts[0] == "block-height" and len(parts) == 2:
            return 200, rpc("getblockhash", int(parts[1]))
        if parts[0] == "block" and len(parts) == 3 and parts[2] == "header":
            return 200, rpc("getblockheader", parts[1], False)
        if parts[0] != "tx" or len(parts) < 3:
            return 404, "unknown"
        txid = parts[1]
        if parts[2] == "hex":
            return 200, rpc("getrawtransaction", txid, False)
        dec = rpc("getrawtransaction", txid, True)
        block = dec.get("blockhash") if dec.get("confirmations", 0) > 0 else None
        if parts[2] == "status":
            if not block:
                return 200, json.dumps({"confirmed": False})
            h = rpc("getblockheader", block)["height"]
            return 200, json.dumps({"confirmed": True, "block_height": h, "block_hash": block})
        if parts[2] == "outspend" and len(parts) == 4:
            unspent = rpc("gettxout", txid, int(parts[3]), True)
            return 200, json.dumps({"spent": unspent is None})
        if parts[2] == "merkle-proof" and block:
            txs = rpc("getblock", block, 1)["tx"]
            h = rpc("getblockheader", block)["height"]
            pos = txs.index(txid)
            return 200, json.dumps({"block_height": h, "merkle": self.make_branch(txs, pos), "pos": pos})
        return 404, "unknown"

    def freeze(self, paths):
        self.snapshot = {p: self.honest(p) for p in paths}
