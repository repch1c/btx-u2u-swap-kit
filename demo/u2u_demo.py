#!/usr/bin/env python3
"""User-to-user BTX/BTC swap on regtest: two light wallets, no node on either side (11.12.2026).

  python3 -I u2u_demo.py --bin <dir with btxd, bitcoind> --pylib <dir with btx_swap> \
      --btx-tree <btx source tree> --out <run dir> [--only <scenario prefix>]

Roles (PROTOKOLL.md, section 1):
  maker  = a normal app user who posted an offer; taker = a normal app user who takes it.
  The taker locks first on the LONG leg, the maker second on the SHORT leg. The taker claims the
  short leg and so reveals the secret; the maker (or a watchtower for it) claims the long leg.
  Neither wallet runs a node: BTX is read through two index operators (Esplora, quorum 2), BTC through
  two independent sources that must agree. Only the watchtowers have nodes.

Two directions:
  btc_to_btx: the taker pays BTC (long leg, 24 BTC blocks), the maker pays BTX (short leg, 60 BTX blocks)
  btx_to_btc: the taker pays BTX (long leg, 200 BTX blocks), the maker pays BTC (short leg, 12 BTC blocks)

What is real and what stands in (say so in every report):
  - core: btx-swap-core (core/wallet-core, with the BTC claim) through its native runner, which answers
    byte for byte as the JS package (js/test/diff.mjs, js/test/claim.mjs): BTC HTLC, BTX P2MR HTLC
    with the ML-DSA-44 profile, BTC claim sighash and finish (also presigned), HTLC script parsing.
  - BTX index quorum: the Python reference (pylib/btx_swap/btxindex) against two MiniEsplora
    servers over the regtest btxd (stand-ins for btxscan.io and esplora.btxbyronbay.com).
  - BTC sources: two RPC views of the regtest bitcoind (stand-ins for two public BTC services).
  - PQ signatures (BTX claim, BTX refund, BTX presign): a btxd wallet per user that holds only that
    user's swap keys. Stand-in for qID: qID 0.7.1 builds and signs claim and refund (interop 28/28),
    but refuses to presign a claim without the secret (A62-06) until it has an opt-in presign mode.
  - paying into an HTLC: the user's ordinary wallet (btxd/bitcoind wallets here), any wallet can.
Regtest only, loopback only; nodes end through RPC stop; only own child processes.
"""
import argparse
import hashlib
import json
import os
import secrets
import subprocess
import sys
import tempfile
import time
import urllib.request
from decimal import Decimal
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import labkit as r  # noqa: E402

# ---------------------------------------------------------------- policy (lab values)
BTC_SPACING, BTX_SPACING = 600, 90
WINDOW_S = 3600            # the maker needs this long between the secret going public and its long-leg refund
MIN_CONF = {"btc": 2, "btx": 3}
CLAIM_MARGIN = {"btc": 2, "btx": 10}  # the taker claims the short leg only with this many blocks left
LEGS = {"btc_to_btx": {"long": ("btc", 24), "short": ("btx", 60)},
        "btx_to_btc": {"long": ("btx", 200), "short": ("btc", 12)}}
AMOUNT = {"btc": 50_000_000, "btx": 200_000_000}   # 0.5 BTC, 2 BTX
FEE_LEVELS = {"btc": [10, 400, 2000], "btx": [2000, 20000, 200000]}  # presigned claim levels
FEE = {"btc": 2000, "btx": 20000}   # ordinary claims and refunds
BUMP_AFTER_BLOCKS = 1  # a tower steps its fee up when its last level is not in a block after this many
MIN_TOWER_ACKS = 2     # the maker locks only after this many towers confirmed they hold claim and refund
PRESIGN_MARGIN = {"btc": 6, "btx": 40}  # no presign within the maker's window (1 h) of the long-leg refund
# btxd's native min_refund_margin (walletprocesspsbt htlc_presign, buildhtlcclaim) allows signing only while
# refund_height - tip > margin. The wallet's claim rule allows left >= CLAIM_MARGIN, so the same rule natively
# is CLAIM_MARGIN - 1. The presign rule is already strict, so it maps 1:1.
NATIVE_CLAIM_MARGIN_BTX = CLAIM_MARGIN["btx"] - 1
NATIVE_PRESIGN_MARGIN_BTX = PRESIGN_MARGIN["btx"]
SPACING = {"btc": BTC_SPACING, "btx": BTX_SPACING}
# Demo mutants (check that the scenarios can fail): tower_off, claim_rules_off, maker_hash_off, maker_conf_off,
# tower_no_refund (towers ignore the refund), tower_refund_after_secret, tower_no_bump, no_ack_check, allow_bump.
# Never set in a real run.
MUTANT = os.environ.get("U2U_MUTANT", "")
INDEX_RETRIES = []  # every time an index did not answer and the wallet asked the quorum again
CURRENT = {"scenario": None}


def sats(v):
    return int(Decimal(str(v)) * 10**8)


def coins(n):
    return str(Decimal(n) / Decimal(10**8))


class Core:
    """btx-swap-core's one JSON call, through the native runner (byte-identical to the JS package)."""

    def __init__(self, exe):
        self.p = subprocess.Popen([str(exe)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.calls = 0

    def __call__(self, **req):
        self.p.stdin.write(json.dumps(req) + "\n")
        self.p.stdin.flush()
        ans = json.loads(self.p.stdout.readline())
        self.calls += 1
        if "error" in ans:
            raise CoreReject(ans["error"])
        return ans

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=10)


class CoreReject(Exception):
    pass


class Refused(Exception):
    """A wallet rule said no (this is an expected outcome in several scenarios)."""


# ---------------------------------------------------------------- what a wallet reads (no node)
def _spender(rpc, txid, vout):
    """The txid that spends txid:vout, from the mempool or the last 60 blocks (lab node side)."""
    hit = None
    try:
        hit = rpc("gettxspendingprevout", [{"txid": txid, "vout": vout}])[0].get("spendingtxid")
    except r.RpcError:  # bitcoind has it too; older nodes may not
        hit = None
    if not hit:
        for t in rpc("getrawmempool"):
            d = rpc("getrawtransaction", t, True)
            if any(i.get("txid") == txid and i.get("vout") == vout for i in d["vin"]):
                return t
        tip = rpc("getblockcount")
        for height in range(tip, max(tip - 60, 0), -1):
            for d in rpc("getblock", rpc("getblockhash", height), 2)["tx"]:
                if any(i.get("txid") == txid and i.get("vout") == vout for i in d["vin"]):
                    return d["txid"]
    return hit


def _witness_of(rpc, spender, txid, vout):
    vin = next(i for i in rpc("getrawtransaction", spender, True)["vin"]
               if i.get("txid") == txid and i.get("vout") == vout)
    return vin.get("txinwitness", [])


class DemoEsplora(r.MiniEsplora):
    """MiniEsplora plus two Esplora answers a wallet needs to read a secret: GET /tx/<txid>/outspend/<n>
    with the spender's txid, and GET /tx/<txid> with the inputs' witnesses."""

    def honest(self, path):
        parts = path.strip("/").split("/")
        if len(parts) == 4 and parts[0] == "tx" and parts[2] == "outspend":
            hit = _spender(self.rpc, parts[1], int(parts[3]))
            return 200, json.dumps({"spent": hit is not None, "txid": hit} if hit else {"spent": False})
        if len(parts) == 2 and parts[0] == "tx":
            dec = self.rpc("getrawtransaction", parts[1], True)
            return 200, json.dumps({"txid": dec["txid"], "vin": [
                {"txid": i.get("txid"), "vout": i.get("vout"), "witness": i.get("txinwitness", [])} for i in dec["vin"]]})
        return super().honest(path)

    def get(self, path):
        parts = path.strip("/").split("/")
        if self.mode == "fake_witness" and len(parts) == 2 and parts[0] == "tx":
            code, body = self.honest(path)  # a lying index: every witness item replaced by 32 random bytes
            t = json.loads(body)
            for i in t["vin"]:
                i["witness"] = [secrets.token_hex(32) for _ in i["witness"]]
            return code, json.dumps(t)
        return super().get(path)


def _compact(n):
    return bytes([n]) if n < 0xFD else b"\xfd" + n.to_bytes(2, "little") if n <= 0xFFFF else b"\xfe" + n.to_bytes(4, "little")


def _read_compact(b, i):
    n = b[i]
    if n < 0xFD:
        return n, i + 1
    w = {0xFD: 2, 0xFE: 4, 0xFF: 8}[n]
    return int.from_bytes(b[i + 1:i + 1 + w], "little"), i + 1 + w


def psbt_add_witness_utxo(psbt_b64, value, spk_hex):
    """Put PSBT_IN_WITNESS_UTXO into input 0 (as btxd's wallet_htlc_presign.py does for a funding that is
    not broadcast yet): the refund of the maker's own lock is signed before the lock goes out."""
    import base64
    b = base64.b64decode(psbt_b64)
    assert b[:5] == b"psbt\xff"
    i = 5
    while True:  # skip the global map
        klen, i = _read_compact(b, i)
        if klen == 0:
            break
        i += klen
        vlen, i = _read_compact(b, i)
        i += vlen
    spk = bytes.fromhex(spk_hex)
    val = value.to_bytes(8, "little") + _compact(len(spk)) + spk
    entry = _compact(1) + b"\x01" + _compact(len(val)) + val
    return base64.b64encode(b[:i] + entry + b[i:]).decode()


def _get_json(url):
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(url, timeout=10) as f:
        return json.loads(f.read())

class BtcSource:
    """One public BTC service (stand-in): funding by address, tip, spends, broadcast."""

    def __init__(self, name, rpc):
        self.name, self.rpc, self.mode = name, rpc, "honest"

    def tip(self):
        return self.rpc("getblockcount")

    def funding(self, address):
        if self.mode == "fake_funding":  # a lying service: reports a lock that is not on the chain
            return [("ab" * 32, 0, 10 * AMOUNT["btc"], self.tip())]
        res = self.rpc("scantxoutset", "start", [f"addr({address})"])
        return sorted((u["txid"], u["vout"], sats(u["amount"]), u["height"]) for u in res.get("unspents", []))

    def spend_witness(self, txid, vout):
        if self.mode == "hide_spend":
            return None
        hit = _spender(self.rpc, txid, vout)
        if hit and self.mode == "fake_witness":
            return [secrets.token_hex(32) for _ in _witness_of(self.rpc, hit, txid, vout)]
        return _witness_of(self.rpc, hit, txid, vout) if hit else None

    def send(self, raw):
        try:
            return "accepted", self.rpc("sendrawtransaction", raw)
        except r.RpcError as e:
            return "refused", str(e)[:160]


def btc_view(sources, address, min_value):
    """All sources must report the same outputs at the address. Returns (code, output, tip_min, tip_max)."""
    answers = [s.funding(address) for s in sources]
    tips = [s.tip() for s in sources]
    if any(a != answers[0] for a in answers):
        return "BTC_DISAGREE", None, min(tips), max(tips)
    for txid, vout, value, height in answers[0]:
        if value >= min_value:
            conf = min(tips) - height + 1
            if conf < MIN_CONF["btc"]:
                return "BTC_TOO_SHALLOW", None, min(tips), max(tips)
            return "OK", {"txid": txid, "vout": vout, "value": value, "height": height}, min(tips), max(tips)
    return ("BTC_WRONG_OUTPUT" if answers[0] else "BTC_NOT_FOUND"), None, min(tips), max(tips)


def btc_send(sources, raw):
    out = [s.send(raw) for s in sources]
    return any(o[0] == "accepted" for o in out), out


def btx_tip(indexes):
    tips = []
    for ix in indexes:
        try:
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(ix.base + "/blocks/tip/height", timeout=10) as f:
                tips.append(int(f.read()))
        except Exception:  # noqa: BLE001
            pass
    if len(tips) < 2:
        raise Refused("BTX_TIP_UNAVAILABLE")
    return min(tips), max(tips)


# ---------------------------------------------------------------- the light wallet
class Wallet:
    """One app user. State file (0600) holds everything to finish or refund; keys in a key store file.
    PQ signatures through `signer` (btxd wallet with only this user's swap keys; stand-in for qID)."""

    def __init__(self, name, w, state_path):
        self.name, self.w, self.path = name, w, Path(state_path)
        self.keystore = self.path.with_name(self.path.stem + "_keys.json")
        self.s = {}

    # --- persistence
    def save(self):
        tmp = self.path.with_suffix(".tmp")
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        with os.fdopen(fd, "w") as f:
            json.dump(self.s, f, indent=1)
        os.replace(tmp, self.path)

    @classmethod
    def load(cls, name, w, path):
        x = cls(name, w, path)
        x.s = json.loads(Path(path).read_text())
        if x.s.get("secret") and hashlib.sha256(bytes.fromhex(x.s["secret"])).hexdigest() != x.s["hash"]:
            raise RuntimeError("STATE_INVALID")
        if x.s.get("hash"):
            again = x.w.scripts(x.s)
            for leg in ("long", "short"):
                if again[leg] != x.s[leg]["htlc"]:
                    raise RuntimeError("STATE_INVALID")  # re-derived scripts must match the file
        return x

    def _keys(self):
        return json.loads(self.keystore.read_text()) if self.keystore.exists() else {}

    def btc_key(self, ref=None):
        from cryptography.hazmat.primitives.asymmetric import ec
        keys = self._keys()
        if ref is None:
            ref = f"btc:{secrets.token_hex(4)}"
            keys[ref] = f"{ec.generate_private_key(ec.SECP256K1()).private_numbers().private_value:064x}"
            fd = os.open(self.keystore.with_suffix(".tmp"), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            with os.fdopen(fd, "w") as f:
                json.dump(keys, f)
            os.replace(self.keystore.with_suffix(".tmp"), self.keystore)
        priv = ec.derive_private_key(int(keys[ref], 16), ec.SECP256K1())
        return ref, priv, self.w.pub(priv)

    def signer(self):
        return self.s["signer"]

    def btx_key(self):
        """A fresh PQ key of this user (stand-in qID: a btxd wallet that only holds swap keys).
        For a key that presigns, the wallet's first key, so its private descriptor can be imported."""
        name = f"q_{self.name}_{secrets.token_hex(3)}"
        self.w.brpc("createwallet", name)
        addr = self.w.brpc("getnewaddress", "", "p2mr", wallet=name)
        pub = self.w.brpc("exportpqkey", addr, wallet=name)["pubkey"]
        body = next(d["desc"] for d in self.w.brpc("listdescriptors", True, wallet=name)["descriptors"]
                    if d["desc"].startswith("mr(pqhd(") and not d["internal"]).split("#")[0]
        return {"wallet": name, "pub": pub, "keyexpr": body[body.index("pqhd("):body.index("/*)") + 3]}


class World:
    def __init__(self, brpc, crpc, indexes, servers, sources, core, btx_swap):
        self.brpc, self.crpc, self.indexes, self.servers, self.sources = brpc, crpc, indexes, servers, sources
        self.core, self.bx = core, btx_swap
        self.mine_btx_addr = brpc("getnewaddress", "", "p2mr", wallet="miner")
        self.mine_btc_addr = crpc("getnewaddress", "", "bech32", wallet="btc_alice")
        self.fresh = set()  # chains just rolled back: the next block must not equal the invalidated one

    @staticmethod
    def pub(priv):
        from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat
        return priv.public_key().public_bytes(Encoding.X962, PublicFormat.CompressedPoint).hex()

    def mine(self, chain, n=1):
        if n <= 0:
            return
        if chain in self.fresh:  # a new coinbase address, so the block differs from the one rolled back
            self.fresh.discard(chain)
            rpc, kind = (self.brpc, "p2mr") if chain == "btx" else (self.crpc, "bech32")
            rpc("generatetoaddress", 1, rpc("getnewaddress", "", kind, wallet="miner" if chain == "btx" else "btc_alice"),
                wallet=None)
            n -= 1
            if n <= 0:
                return
        rpc, addr = (self.brpc, self.mine_btx_addr) if chain == "btx" else (self.crpc, self.mine_btc_addr)
        while n > 0:  # in batches: one RPC that mines hundreds of blocks can outlast the RPC timeout
            k = min(n, 20)
            rpc("generatetoaddress", k, addr)
            n -= k

    def tip(self, chain):  # lab only: the test driver, never a wallet
        return (self.brpc if chain == "btx" else self.crpc)("getblockcount")

    def mine_to(self, chain, h):
        self.mine(chain, h - self.tip(chain))

    def scripts(self, s):
        """Both HTLCs of a swap, derived by the core from the agreed terms (no node)."""
        out = {}
        for leg in ("long", "short"):
            t = s[leg]
            if t["chain"] == "btc":
                h = self.core(cmd="btc_htlc", chain="regtest", hash=s["hash"], claim_pub=t["claim_pub"],
                              refund_pub=t["refund_pub"], refund_height=t["refund_height"])
                out[leg] = {"script": h["script"], "address": h["address"], "script_pubkey": h["script_pubkey"]}
            else:
                h = self.core(cmd="p2mr_htlc", chain="regtest", hash=s["hash"], claim_pub=t["claim_pub"],
                              refund_locktime=t["refund_height"], refund_pub=t["refund_pub"],
                              key_profile="ml-dsa-44", chain_state=t["chain_state"])
                out[leg] = {"descriptor": h["descriptor"], "address": h["address"], "script_pubkey": h["script_pubkey"]}
        return out

    # --- reading a BTX lock through the index quorum
    def btx_lock(self, txid, vout, script_pubkey, min_value):
        """The index quorum's verdict. An index that does not answer (timeout) makes the quorum refuse;
        like an app, the wallet asks again, at most twice. Any other refusal stands."""
        req = self.bx["LockRequest"](txid, vout, script_pubkey, min_value, MIN_CONF["btx"])
        for attempt in range(3):
            v = self.bx["check_lock"](self.indexes, req)
            if v.ok or not any(x.outcome == "UNAVAILABLE" for x in v.votes):
                return v
            INDEX_RETRIES.append({"scenario": CURRENT["scenario"], "code": v.code, "attempt": attempt + 1,
                                  "votes": [(x.operator, x.outcome, x.detail[:80]) for x in v.votes]})
            time.sleep(2)
        return v

    def btx_find_output(self, txid, address):
        dec = self.brpc("getrawtransaction", txid, True)
        return next(o["n"] for o in dec["vout"] if o["scriptPubKey"].get("address") == address)


def plan_ok(direction, tips_max, long_refund, short_refund):
    """Before the taker locks and again before the maker locks: the long leg must outlast the short leg
    by the maker's window, and the short leg must leave room for depth and the taker's claim margin."""
    (lc, _), (sc, _) = LEGS[direction]["long"], LEGS[direction]["short"]
    long_left = (long_refund - tips_max[lc]) * SPACING[lc]
    short_left = (short_refund - tips_max[sc]) * SPACING[sc]
    return long_left >= short_left + WINDOW_S and short_refund - tips_max[sc] > CLAIM_MARGIN[sc] + MIN_CONF[sc]


# ---------------------------------------------------------------- the swap, step by step
class Swap:
    """Messages between the two wallets go through the offer board in the app (not part of this demo):
    here they are plain dicts handed over in memory."""

    def __init__(self, w, direction, tag, root):
        self.w, self.direction, self.tag, self.root = w, direction, tag, root
        self.maker = Wallet(f"maker_{tag}", w, root / f"maker_{tag}.json")
        self.towers = [Watchtower(f"A_{tag}", w), Watchtower(f"B_{tag}", w)]  # the maker's chosen towers
        self.min_tower_acks = MIN_TOWER_ACKS  # 0 for an always-on maker that watches its swaps itself
        self.taker = Wallet(f"taker_{tag}", w, root / f"taker_{tag}.json")
        self.log = []

    def note(self, what):
        self.log.append(what)

    def reload(self):  # a restart of both apps: only their files
        self.maker = Wallet.load(self.maker.name, self.w, self.maker.path)
        self.taker = Wallet.load(self.taker.name, self.w, self.taker.path)
        self.note("restart: both wallets reloaded from their files")

    def tips(self):
        _, bmax = btx_tip(self.w.indexes)
        cmax = max(s.tip() for s in self.w.sources)
        return {"btx": bmax, "btc": cmax}

    # 1. the maker posts an offer (its keys for both legs)
    def offer(self):
        m = self.maker
        lc, sc = LEGS[self.direction]["long"][0], LEGS[self.direction]["short"][0]
        o = {"direction": self.direction}
        # long leg: the maker claims; short leg: the maker refunds
        if lc == "btc":
            ref, _, pub = m.btc_key()
            o["long_claim"] = {"pub": pub, "ref": ref}
            k = m.btx_key()
            o["short_refund"] = {"pub": k["pub"], "signer": k}
        else:
            k = m.btx_key()
            o["long_claim"] = {"pub": k["pub"], "signer": k}
            ref, _, pub = m.btc_key()
            o["short_refund"] = {"pub": pub, "ref": ref}
        m.s = {"role": "maker", "offer": o}
        m.save()
        return {"direction": self.direction, "long_claim_pub": o["long_claim"]["pub"],
                "short_refund_pub": o["short_refund"]["pub"]}

    # 2. the taker accepts: secret, its keys, both heights; derives both HTLCs; handshake
    def accept(self, board_offer):
        t = self.taker
        d = self.direction
        (lc, lblocks), (sc, sblocks) = LEGS[d]["long"], LEGS[d]["short"]
        tips = self.tips()
        secret = secrets.token_bytes(32)
        s = {"role": "taker", "direction": d, "secret": secret.hex(), "hash": hashlib.sha256(secret).hexdigest()}
        if lc == "btc":
            ref, _, pub = t.btc_key()
            s["long"] = {"chain": "btc", "claim_pub": board_offer["long_claim_pub"], "refund_pub": pub,
                         "refund_ref": ref, "refund_height": tips["btc"] + lblocks}
            k = t.btx_key()
            s["short"] = {"chain": "btx", "claim_pub": k["pub"], "claim_signer": k,
                          "refund_pub": board_offer["short_refund_pub"], "refund_height": tips["btx"] + sblocks,
                          "chain_state": {"tip_height": tips["btx"], "mldsa_disable_height": None}}
        else:
            k = t.btx_key()
            s["long"] = {"chain": "btx", "claim_pub": board_offer["long_claim_pub"], "refund_pub": k["pub"],
                         "refund_signer": k, "refund_height": tips["btx"] + lblocks,
                         "chain_state": {"tip_height": tips["btx"], "mldsa_disable_height": None}}
            ref, _, pub = t.btc_key()
            s["short"] = {"chain": "btc", "claim_pub": pub, "claim_ref": ref,
                          "refund_pub": board_offer["short_refund_pub"], "refund_height": tips["btc"] + sblocks}
        if not plan_ok(d, tips, s["long"]["refund_height"], s["short"]["refund_height"]):
            raise Refused("PLAN_DEADLINES")
        h = self.w.scripts(s)
        for leg in ("long", "short"):
            s[leg]["htlc"] = h[leg]
            if s[leg]["chain"] == "btx":  # lab cross-check only: btxd derives the same address
                if self.w.brpc("deriveaddresses", h[leg]["descriptor"])[0] != h[leg]["address"]:
                    raise RuntimeError("P2MR_MISMATCH_WITH_BTXD")
        t.s = s
        t.save()
        t2 = Wallet.load(t.name, self.w, t.path)  # read the file back before paying anything
        if t2.s != s:
            raise RuntimeError("STATE_READBACK")
        terms = {k: s[k] for k in ("direction", "hash")}
        terms["long"] = {k: s["long"][k] for k in ("chain", "claim_pub", "refund_pub", "refund_height")}
        terms["short"] = {k: s["short"][k] for k in ("chain", "claim_pub", "refund_pub", "refund_height")}
        for leg in ("long", "short"):
            if "chain_state" in s[leg]:
                terms[leg]["chain_state"] = s[leg]["chain_state"]
        return terms

    # 3. handshake: the maker is online, the offer still stands, the terms use its keys, the plan holds
    def handshake(self, terms):
        m = self.maker
        o = m.s["offer"]
        if terms["long"]["claim_pub"] != o["long_claim"]["pub"] or terms["short"]["refund_pub"] != o["short_refund"]["pub"]:
            raise Refused("TERMS_KEYS")
        if not plan_ok(self.direction, self.tips(), terms["long"]["refund_height"], terms["short"]["refund_height"]):
            raise Refused("PLAN_DEADLINES")
        s = dict(terms, role="maker", offer=o)
        h = self.w.scripts(s)
        for leg in ("long", "short"):
            s[leg] = dict(s[leg], htlc=h[leg])
        m.s = s
        m.save()
        return {"ok": True}

    # 4. the taker locks the long leg from any wallet
    def taker_lock(self, amount=None):
        t = self.taker
        leg = t.s["long"]
        amount = amount or AMOUNT[leg["chain"]]
        if leg["chain"] == "btc":
            txid = self.w.crpc("sendtoaddress", leg["htlc"]["address"], coins(amount), wallet="btc_alice")
        else:
            txid = self.w.brpc("sendtoaddress", leg["htlc"]["address"], coins(amount), wallet="u_taker")
        t.s["long"]["lock_txid"] = txid
        t.s["long"]["lock_vout"] = self._vout(leg["chain"], txid, leg["htlc"]["address"])  # the payer knows it
        t.save()
        return txid

    def _vout(self, chain, txid, address):
        rpc = self.w.crpc if chain == "btc" else self.w.brpc
        return next(o["n"] for o in rpc("getrawtransaction", txid, True)["vout"]
                    if o["scriptPubKey"].get("address") == address)

    # 5. the maker sees the long lock through its two sources and locks the short leg
    def maker_lock(self, amount=None, check_only=False, towers=None):
        m = self.maker
        long, short = m.s["long"], m.s["short"]
        if long["chain"] == "btc":
            code, out, tmin, _ = btc_view(self.w.sources, long["htlc"]["address"], AMOUNT["btc"])
            if code != "OK":
                if MUTANT != "maker_conf_off":
                    raise Refused(code)
                # Gegenprobe: the maker believes the outpoint the taker tells it
                tl = self.taker.s["long"]
                out = {"txid": tl["lock_txid"], "vout": tl["lock_vout"], "value": AMOUNT["btc"], "height": tmin}
            m.s["long"]["funding"] = out
        else:
            # the taker tells the maker its outpoint (untrusted: the quorum checks it against the script)
            txid, vout = self.taker.s["long"]["lock_txid"], self.taker.s["long"]["lock_vout"]
            v = self.w.btx_lock(txid, vout, long["htlc"]["script_pubkey"], AMOUNT["btx"])
            if not v.ok and MUTANT != "maker_conf_off":
                raise Refused(v.code)
            m.s["long"]["funding"] = {"txid": txid, "vout": vout, "value": AMOUNT["btx"], "height": v.height}
        if not plan_ok(self.direction, self.tips(), long["refund_height"], short["refund_height"]):
            raise Refused("PLAN_DEADLINES")
        m.save()
        if check_only:
            return None
        # Jpp's order: build the lock, presign the claim of the taker's lock AND the refund of this lock,
        # have the towers confirm they hold both, and only then send the lock.
        amount = amount or AMOUNT[short["chain"]]
        raw, txid, vout = self._build_lock(short, amount)
        m.s["short"].update(lock_txid=txid, vout=vout, lock_raw=raw, lock_value=amount)
        m.save()
        pkg = self.maker_presign(fresh=True)
        towers = self.towers if towers is None else towers
        acks = sum(1 for t in towers if t.take(pkg))
        if acks < self.min_tower_acks and MUTANT != "no_ack_check":
            m.s["short"]["lock_txid"] = None
            m.save()
            raise Refused(f"TOWERS_UNCONFIRMED ({acks} of {self.min_tower_acks})")
        self._send_lock(short["chain"], raw)
        return txid

    def _build_lock(self, short, amount):
        """The maker's lock, signed by its own wallet but not sent yet (its txid is known now)."""
        rpc, wal = (self.w.brpc, "u_maker") if short["chain"] == "btx" else (self.w.crpc, "btc_bob")
        psbt = rpc("walletcreatefundedpsbt", [], [{short["htlc"]["address"]: coins(amount)}], 0,
                   {"replaceable": True}, wallet=wal)["psbt"]
        signed = rpc("walletprocesspsbt", psbt, wallet=wal)
        raw = signed.get("hex") or rpc("finalizepsbt", signed["psbt"])["hex"]
        dec = rpc("decoderawtransaction", raw)
        vout = next(o["n"] for o in dec["vout"] if o["scriptPubKey"].get("address") == short["htlc"]["address"])
        return raw, dec["txid"], vout

    def _send_lock(self, chain, raw):
        if chain == "btx":
            sent = self.w.bx["broadcast"](self.w.indexes, raw)
            if not sent.accepted:
                raise RuntimeError(f"LOCK_NOT_SENT {[x.outcome for x in sent.results]}")
        else:
            ok, how = btc_send(self.w.sources, raw)
            if not ok:
                raise RuntimeError(f"LOCK_NOT_SENT {how}")

    def maker_bump_lock(self, resign):
        """Raise the fee of the maker's lock while it waits in the mempool. The txid changes, so the
        towers' refunds would be dead: the wallet refuses, or signs the refund again and waits for the
        towers again before it sends the bumped lock (Jpp case 7)."""
        m = self.maker
        short = m.s["short"]
        rpc, wal = (self.w.brpc, "u_maker") if short["chain"] == "btx" else (self.w.crpc, "btc_bob")
        bumped = rpc("psbtbumpfee", short["lock_txid"], wallet=wal)["psbt"]
        signed = rpc("walletprocesspsbt", bumped, wallet=wal)
        raw = signed.get("hex") or rpc("finalizepsbt", signed["psbt"])["hex"]
        dec = rpc("decoderawtransaction", raw)
        vout = next(o["n"] for o in dec["vout"] if o["scriptPubKey"].get("address") == short["htlc"]["address"])
        if not resign and MUTANT != "allow_bump":
            raise Refused("LOCK_PINNED_BY_PRESIGNED_REFUND")
        if resign:
            m.s["short"].update(lock_txid=dec["txid"], vout=vout, lock_raw=raw)
            m.save()
            pkg = self.maker_presign(fresh=True)
            acks = sum(1 for t in self.towers if t.take(pkg))
            if acks < MIN_TOWER_ACKS:
                raise Refused(f"TOWERS_UNCONFIRMED ({acks} of {MIN_TOWER_ACKS})")
        else:  # mutant: bumped without signing the refund again
            m.s["short"].update(lock_txid=dec["txid"], vout=vout, lock_raw=raw)
            m.save()
        self._send_lock(short["chain"], raw)
        return dec["txid"]

    # 6. the maker presigns its long-leg claim (fee levels) and hands it to watchtowers
    def maker_presign(self, fresh=False, native_only=False):
        m = self.maker
        if not fresh and m.s.get("package"):
            return m.s["package"]
        long = m.s["long"]
        f = long["funding"]
        packages = []
        if long["chain"] == "btc":
            # the core refuses to presign unless the funding is deep enough and the refund is not near;
            # depth and tip come from the wallet's two sources, read again now
            code, out, tmin, tmax = btc_view(self.w.sources, long["htlc"]["address"], AMOUNT["btc"])
            depth = None
            if MUTANT == "maker_conf_off" and (code != "OK" or out["txid"] != f["txid"]):
                out, depth = f, MIN_CONF["btc"]  # Gegenprobe: the wallet does not read the lock again either
            elif code != "OK" or out["txid"] != f["txid"]:
                raise Refused(code)
            guard = {"funding_depth": depth or tmin - out["height"] + 1, "min_depth": MIN_CONF["btc"],
                     "tip_height": tmax, "margin_blocks": PRESIGN_MARGIN["btc"]}
            _, priv, pub = m.btc_key(m.s["offer"]["long_claim"]["ref"])
            dest = self.w.crpc("getaddressinfo", self.w.crpc("getnewaddress", "", "bech32", wallet="btc_bob"),
                               wallet="btc_bob")["scriptPubKey"]
            from swapnet import bitcoin as btc
            for fee in FEE_LEVELS["btc"]:
                req = {"txid": f["txid"], "vout": f["vout"], "value": str(f["value"]), "fee": str(fee),
                       "destination": dest, "script": long["htlc"]["script"]}
                try:
                    sh = self.w.core(cmd="btc_claim_sighash", presign=guard, **req)
                except CoreReject as e:
                    raise Refused(str(e)) from None
                if sh["claim_pub"] != pub:
                    raise RuntimeError("PRESIGN_WRONG_KEY")
                sig = btc.sign_digest(priv, bytes.fromhex(sh["sighash"])).hex()
                packages.append({"fee": fee, "req": req, "signature": sig, "txid": sh["txid"]})
            m.s["long"]["claim_dest"] = dest
        else:
            # btxd's htlc_presign checks depth and "refund not final"; the wallet adds the same margin as on BTC
            if long["refund_height"] - btx_tip(self.w.indexes)[1] <= PRESIGN_MARGIN["btx"] and not native_only:
                raise Refused("PRESIGN_REFUND_NEAR")
            k = m.s["offer"]["long_claim"]["signer"]
            desc_pub = long["htlc"]["descriptor"].split("#")[0]
            desc_priv = desc_pub.replace(k["pub"], k["keyexpr"])
            desc_priv += "#" + self.w.brpc("getdescriptorinfo", desc_priv)["checksum"]
            res = self.w.brpc("importdescriptors", [{"desc": desc_priv, "range": [0, 0], "timestamp": 0, "active": False}],
                              wallet=k["wallet"])
            if not res[0]["success"] and "current range" not in str(res):  # already imported for this swap
                raise RuntimeError(f"IMPORT {res}")
            dest = self.w.brpc("getnewaddress", "", "p2mr", wallet="u_maker")
            for fee in FEE_LEVELS["btx"]:
                psbt = self.w.brpc("createpsbt", [{"txid": f["txid"], "vout": f["vout"]}],
                                   [{dest: coins(f["value"] - fee)}], 0, True)
                signed = self.w.brpc("walletprocesspsbt", psbt,
                                     {"htlc_presign": True, "p2mr_leaf": {f"{f['txid']}:{f['vout']}": 0},
                                      "min_confirmations": MIN_CONF["btx"],
                                      "min_refund_margin": NATIVE_PRESIGN_MARGIN_BTX}, wallet=k["wallet"])
                if signed.get("complete"):
                    raise RuntimeError("PRESIGN_COMPLETE_WITHOUT_SECRET")
                packages.append({"fee": fee, "psbt": signed["psbt"]})
            m.s["long"]["claim_dest"] = dest
        m.s["long"]["presigned"] = packages
        m.save()
        short = m.s["short"]
        sv = short["vout"]
        level_txids = [p["txid"] if long["chain"] == "btc" else self.w.brpc("decodepsbt", p["psbt"])["tx"]["txid"]
                       for p in packages]
        refund = self._presign_refund()
        pkg = {"direction": self.direction, "hash": m.s["hash"], "long_chain": long["chain"],
               "watch": {"chain": short["chain"], "txid": short["lock_txid"], "vout": sv},
               "funding": {"txid": f["txid"], "vout": f["vout"]}, "level_txids": level_txids,
               "levels": packages, "dest": m.s["long"]["claim_dest"], "refund": refund}
        m.s["package"] = pkg
        m.save()
        return pkg

    def _presign_refund(self):
        """The refund of the maker's own lock, at fee levels, signed before the lock goes out. nLockTime is
        the short timer; the wallet checks the output (its own) and the locktime of every level."""
        m = self.maker
        short = m.s["short"]
        txid, vout, value = short["lock_txid"], short["vout"], short["lock_value"]
        levels = []
        if short["chain"] == "btc":
            _, priv, pub = m.btc_key(m.s["offer"]["short_refund"]["ref"])
            dest = self.w.crpc("getaddressinfo", self.w.crpc("getnewaddress", "", "bech32", wallet="btc_bob"),
                               wallet="btc_bob")["scriptPubKey"]
            from swapnet import bitcoin as btc
            for fee in FEE_LEVELS["btc"]:
                req = {"txid": txid, "vout": vout, "value": str(value), "fee": str(fee), "destination": dest,
                       "script": short["htlc"]["script"]}
                sh = self.w.core(cmd="btc_refund_sighash", **req)
                if sh["refund_pub"] != pub or sh["refund_height"] != short["refund_height"]:
                    raise RuntimeError("REFUND_WRONG_KEY_OR_HEIGHT")
                sig = btc.sign_digest(priv, bytes.fromhex(sh["sighash"])).hex()
                raw = self.w.core(cmd="btc_refund_finish", signature=sig, **req)["tx"]
                levels.append({"fee": fee, "raw": raw, "txid": sh["txid"]})
            dest_addr = self.w.crpc("decodescript", dest)["address"]
        else:
            signer = m.s["offer"]["short_refund"]["signer"]
            self.w.brpc("importdescriptors", [{"desc": short["htlc"]["descriptor"], "timestamp": "now"}],
                        wallet=signer["wallet"])
            dest_addr = self.w.brpc("getnewaddress", "", "p2mr", wallet="u_maker")
            for fee in FEE_LEVELS["btx"]:
                psbt = self.w.brpc("createpsbt", [{"txid": txid, "vout": vout}], [{dest_addr: coins(value - fee)}],
                                   short["refund_height"], True)
                psbt = psbt_add_witness_utxo(psbt, value, short["htlc"]["script_pubkey"])
                signed = self.w.brpc("walletprocesspsbt", psbt, {"p2mr_leaf": {f"{txid}:{vout}": 1}, "finalize": False},
                                     wallet=signer["wallet"])
                fin = self.w.brpc("finalizepsbt", signed["psbt"])
                if not fin.get("complete"):
                    raise RuntimeError("REFUND_NOT_COMPLETE")
                dec = self.w.brpc("decoderawtransaction", fin["hex"])
                if (dec["locktime"] != short["refund_height"] or len(dec["vout"]) != 1
                        or dec["vout"][0]["scriptPubKey"].get("address") != dest_addr):
                    raise RuntimeError("REFUND_WRONG_OUTPUT_OR_LOCKTIME")
                levels.append({"fee": fee, "raw": fin["hex"], "txid": dec["txid"]})
        return {"chain": short["chain"], "height": short["refund_height"], "lock": {"txid": txid, "vout": vout},
                "levels": levels, "txids": [x["txid"] for x in levels], "dest": dest_addr}

    # 7. the taker sees the short lock through its sources and claims it (reveals the secret)
    def taker_claim(self, check_only=False, force=False, native_only=False):
        t = self.taker
        short = t.s["short"]
        # the maker tells the taker its outpoint (untrusted)
        txid, vout = self.maker.s["short"]["lock_txid"], self.maker.s["short"]["vout"]
        if short["chain"] == "btx":
            v = self.w.btx_lock(txid, vout, short["htlc"]["script_pubkey"], AMOUNT["btx"])
            if not v.ok and MUTANT != "claim_rules_off" and not force:
                raise Refused(v.code)
            left = short["refund_height"] - (v.tip_max or 0)
            value = AMOUNT["btx"]
        else:
            code, out, _, tmax = btc_view(self.w.sources, short["htlc"]["address"], AMOUNT["btc"])
            if code != "OK" and MUTANT != "claim_rules_off" and not force:
                raise Refused(code)
            if out:
                txid, vout, value = out["txid"], out["vout"], out["value"]
            else:
                value = sats(self.w.crpc("getrawtransaction", txid, True)["vout"][vout]["value"])
            left = short["refund_height"] - tmax
        if left < CLAIM_MARGIN[short["chain"]] and MUTANT != "claim_rules_off" and not force and not native_only:
            raise Refused(f"DEADLINE ({left} blocks left)")
        if check_only:
            return None
        if short["chain"] == "btx" and force:
            # an attacking taker does not use buildhtlcclaim (it refuses a claim once the refund path is
            # final): it presigns its claim leaf with allow_late_claim and finalizes with the preimage
            k = short["claim_signer"]
            desc_priv = short["htlc"]["descriptor"].split("#")[0].replace(k["pub"], k["keyexpr"])
            desc_priv += "#" + self.w.brpc("getdescriptorinfo", desc_priv)["checksum"]
            self.w.brpc("importdescriptors", [{"desc": desc_priv, "range": [0, 0], "timestamp": 0, "active": False}],
                        wallet=k["wallet"])
            dest = self.w.brpc("getnewaddress", "", "p2mr", wallet="u_taker")
            psbt = self.w.brpc("createpsbt", [{"txid": txid, "vout": vout}], [{dest: coins(AMOUNT["btx"] - FEE["btx"])}], 0, True)
            signed = self.w.brpc("walletprocesspsbt", psbt, {"htlc_presign": True, "p2mr_leaf": {f"{txid}:{vout}": 0},
                                                            "allow_late_claim": True}, wallet=k["wallet"])
            built = {"hex": self.w.brpc("finalizepsbt", signed["psbt"], True, [t.s["secret"]])["hex"]}
            sent = self.w.bx["broadcast"](self.w.indexes, built["hex"])
            ok, how = sent.accepted, [x.outcome for x in sent.results]
            claim_txid, raw = sent.txid, built["hex"]
        elif short["chain"] == "btx":
            k = short["claim_signer"]
            self.w.brpc("importdescriptors", [{"desc": short["htlc"]["descriptor"], "timestamp": 0}], wallet=k["wallet"])
            dest = self.w.brpc("getnewaddress", "", "p2mr", wallet="u_taker")
            # the same claim rule natively (the claim_rules_off mutant switches both off)
            opts = {} if MUTANT == "claim_rules_off" else {"min_refund_margin": NATIVE_CLAIM_MARGIN_BTX}
            built = self.w.brpc("buildhtlcclaim", short["htlc"]["descriptor"], {"txid": txid, "vout": vout},
                                t.s["secret"], dest, FEE["btx"], opts, wallet=k["wallet"])
            sent = self.w.bx["broadcast"](self.w.indexes, built["hex"])
            ok, how = sent.accepted, [x.outcome for x in sent.results]
            claim_txid, raw = sent.txid, built["hex"]
        else:
            _, priv, pub = t.btc_key(short["claim_ref"])
            dest = self.w.crpc("getaddressinfo", self.w.crpc("getnewaddress", "", "bech32", wallet="btc_alice"),
                               wallet="btc_alice")["scriptPubKey"]
            from swapnet import bitcoin as btc
            req = {"txid": txid, "vout": vout, "value": str(value), "fee": str(FEE["btc"]),
                   "destination": dest, "script": short["htlc"]["script"]}
            sh = self.w.core(cmd="btc_claim_sighash", secret=t.s["secret"], **req)
            sig = btc.sign_digest(priv, bytes.fromhex(sh["sighash"])).hex()
            raw = self.w.core(cmd="btc_claim_finish", signature=sig, secret=t.s["secret"], **req)["tx"]
            ok, how = btc_send(self.w.sources, raw)
            claim_txid = sh["txid"]
        # the wallet keeps the raw claim and sends it again until it is deep (see resend)
        t.s["short"]["claim"] = {"txid": claim_txid, "dest": dest, "fee": FEE[short["chain"]], "raw": raw}
        t.save()
        return {"claimed": ok, "sent": how, "txid": claim_txid, "dest": dest, "raw": raw}

    # 8. the maker is online: it reads the secret through its own sources (no node) and claims
    def maker_secret(self):
        m = self.maker
        short, h = m.s["short"], m.s["hash"]
        txid, vout = short["lock_txid"], short["vout"]
        seen = []
        if short["chain"] == "btx":
            for ix in self.w.indexes:
                try:
                    o = _get_json(f"{ix.base}/tx/{txid}/outspend/{vout}")
                    if not o.get("spent") or not o.get("txid"):
                        seen.append((ix.operator, "unspent"))
                        continue
                    t = _get_json(f"{ix.base}/tx/{o['txid']}")
                    items = next(i["witness"] for i in t["vin"] if i["txid"] == txid and i["vout"] == vout)
                except Exception as e:  # noqa: BLE001
                    seen.append((ix.operator, f"error {e!r}"[:60]))
                    continue
                for item in items:  # whatever an index says, only a secret that matches the hash counts
                    if len(item) == 64 and (MUTANT == "maker_hash_off" or hashlib.sha256(bytes.fromhex(item)).hexdigest() == h):
                        return item, ix.operator, seen
                seen.append((ix.operator, "no matching secret"))
        else:
            for src in self.w.sources:
                items = src.spend_witness(txid, vout)
                for item in items or []:
                    if len(item) == 64 and (MUTANT == "maker_hash_off" or hashlib.sha256(bytes.fromhex(item)).hexdigest() == h):
                        return item, src.name, seen
                seen.append((src.name, "unspent" if items is None else "no matching secret"))
        return None, None, seen

    def maker_claim_online(self, package):
        secret, source, seen = self.maker_secret()
        if not secret:
            return {"claimed": False, "why": "NO_SECRET", "seen": seen}
        m = self.maker
        long = m.s["long"]
        tries = []
        if long["chain"] == "btc":
            for lv in package["levels"]:  # its own presigned claim, fee level by fee level
                raw = self.w.core(cmd="btc_claim_finish", signature=lv["signature"], secret=secret, **lv["req"])["tx"]
                ok, how = btc_send(self.w.sources, raw)
                tries.append({"fee": lv["fee"], "result": "accepted" if ok else how[0][1][:90]})
                if ok:
                    return {"claimed": True, "secret_from": source, "fee": lv["fee"], "tries": tries,
                            "dest": package["dest"], "seen": seen, "raw": raw,
                            "txid": how[0][1] if how[0][0] == "accepted" else how[1][1]}
            return {"claimed": False, "why": "FEE_LEVELS", "tries": tries}
        # BTX: a fresh claim with the secret (stand-in qID, which can sign a claim with the preimage)
        k = m.s["offer"]["long_claim"]["signer"]
        f = long["funding"]
        built = self.w.brpc("buildhtlcclaim", long["htlc"]["descriptor"], {"txid": f["txid"], "vout": f["vout"]},
                            secret, package["dest"], FEE["btx"], wallet=k["wallet"])
        sent = self.w.bx["broadcast"](self.w.indexes, built["hex"])
        return {"claimed": sent.accepted, "secret_from": source, "fee": FEE["btx"], "dest": package["dest"],
                "sent": [x.outcome for x in sent.results], "seen": seen, "raw": built["hex"], "txid": sent.txid}

    def maker_watch(self, refund=True):
        """An always-on maker without towers checks in, without a node: secret seen -> claim the long leg;
        otherwise, once the short timer has passed and its lock is unspent -> refund its lock (Jpp's case).
        Never a refund once it saw the secret. refund=False: a maker that only claims (J8M)."""
        m = self.maker
        secret, _, seen = self.maker_secret()
        if secret or m.s.get("secret_seen"):
            m.s["secret_seen"] = True
            m.save()
            return dict(self.maker_claim_online(m.s["package"]), action="claim")
        if not refund:
            return {"action": "none", "seen": seen}
        short = m.s["short"]
        tip = btx_tip(self.w.indexes)[0] if short["chain"] == "btx" else min(src.tip() for src in self.w.sources)
        if tip < short["refund_height"]:
            return {"action": "wait", "tip": tip, "refund_height": short["refund_height"]}
        if not seen or any(x[1] != "unspent" for x in seen):  # every source must say unspent
            return {"action": "wait", "seen": seen}
        return dict(self.refund_short(), action="refund")

    # refunds
    def refund_long(self):
        """The taker takes the long leg back after its height (from its file and key store)."""
        t = Wallet.load(self.taker.name, self.w, self.taker.path)
        leg = t.s["long"]
        return self._refund(t, leg, leg["lock_txid"], who="taker")

    def refund_short(self, send=True):
        m = Wallet.load(self.maker.name, self.w, self.maker.path)
        leg = m.s["short"]
        return self._refund(m, leg, leg["lock_txid"], who="maker", send=send)

    def _refund(self, wallet, leg, txid, who, send=True):
        if leg["chain"] == "btc":
            dec = self.w.crpc("getrawtransaction", txid, True)
            vout = next(o["n"] for o in dec["vout"] if o["scriptPubKey"].get("address") == leg["htlc"]["address"])
            value = sats(dec["vout"][vout]["value"])
            ref = leg.get("refund_ref") or wallet.s["offer"]["short_refund"]["ref"]
            _, priv, pub = wallet.btc_key(ref)
            bw = "btc_alice" if who == "taker" else "btc_bob"
            dest = self.w.crpc("getaddressinfo", self.w.crpc("getnewaddress", "", "bech32", wallet=bw), wallet=bw)["scriptPubKey"]
            from swapnet import bitcoin as btc
            tx = btc.build_spend(txid, vout, value, FEE["btc"], bytes.fromhex(dest), bytes.fromhex(leg["htlc"]["script"]),
                                 priv, refund_height=leg["refund_height"], expected_pubkey=bytes.fromhex(pub))
            if not send:
                return {"raw": tx.encode().hex(), "txid": tx.txid, "dest": dest}
            ok, how = btc_send(self.w.sources, tx.encode().hex())
            return {"refunded": ok, "sent": how, "txid": tx.txid, "dest": dest, "value": value - FEE["btc"]}
        vout = self.w.btx_find_output(txid, leg["htlc"]["address"])
        signer = leg.get("refund_signer") or wallet.s["offer"]["short_refund"]["signer"]
        self.w.brpc("importdescriptors", [{"desc": leg["htlc"]["descriptor"], "timestamp": 0}], wallet=signer["wallet"])
        uw = "u_taker" if who == "taker" else "u_maker"
        dest = self.w.brpc("getnewaddress", "", "p2mr", wallet=uw)
        try:
            built = self.w.brpc("buildhtlcrefund", leg["htlc"]["descriptor"], {"txid": txid, "vout": vout}, dest,
                                leg["refund_height"], FEE["btx"], wallet=signer["wallet"])
        except r.RpcError as e:
            return {"refunded": False, "sent": [str(e)[:160]]}
        if not send:
            return {"raw": built["hex"], "txid": self.w.brpc("decoderawtransaction", built["hex"])["txid"], "dest": dest}
        sent = self.w.bx["broadcast"](self.w.indexes, built["hex"])
        return {"refunded": sent.accepted, "sent": [x.outcome for x in sent.results], "txid": sent.txid,
                "dest": dest, "value": AMOUNT["btx"] - FEE["btx"]}


# ---------------------------------------------------------------- watchtowers (they have nodes)
class Watchtower:
    """A watchtower (it runs nodes). It holds the maker's presigned claims of the taker's lock and the
    maker's presigned refunds of its own lock, each at a few fee levels, plus the hashlock, both
    outpoints and both timers; no key (Jpp's minimal tower, #706 group, 13.12.2026):
    - secret seen (the maker's lock spent with the preimage, mempool included): complete the claim and
      send it on the other chain, stepping the fee up until it confirms;
    - short timer reached, the maker's lock unspent, no secret seen: send the refund, same ladder;
    - never a refund once it saw the secret; never waits for another tower.
    It holds no money and cannot redirect it: the signatures fix inputs, outputs and fees.
    mode: normal | down (confirmed, then went offline) | blind (sees blocks, not the mempool)
          | silent (never confirms it holds the package) | claim_only (old tower without the refund)"""

    def __init__(self, name, w, evil=False, mode="normal"):
        self.name, self.w, self.evil, self.mode = name, w, evil, mode
        self.jobs, self.report = [], []

    def take(self, package):
        if self.mode == "silent":
            return False
        job = dict(package, done=False)
        if self.mode == "claim_only":
            job.pop("refund", None)
        self.jobs.append(job)
        return True

    def _rpc(self, chain):
        return self.w.crpc if chain == "btc" else self.w.brpc

    def _secret(self, job):
        wch, h = job["watch"], job["hash"]
        rpc = self._rpc(wch["chain"])
        hit = None
        if self.mode != "blind":
            if wch["chain"] == "btx":
                hit = rpc("gettxspendingprevout", [{"txid": wch["txid"], "vout": wch["vout"]}])[0].get("spendingtxid")
            else:
                for t in rpc("getrawmempool"):
                    d = rpc("getrawtransaction", t, True)
                    if any(i.get("txid") == wch["txid"] and i.get("vout") == wch["vout"] for i in d["vin"]):
                        hit = t
                        break
        if not hit:
            tip = rpc("getblockcount")
            for height in range(tip, max(tip - 60, 0), -1):
                for d in rpc("getblock", rpc("getblockhash", height), 2)["tx"]:
                    if any(i.get("txid") == wch["txid"] and i.get("vout") == wch["vout"] for i in d["vin"]):
                        hit = d["txid"]
                        break
                if hit:
                    break
        if not hit:
            return None
        vin = next(i for i in rpc("getrawtransaction", hit, True)["vin"]
                   if i.get("txid") == wch["txid"] and i.get("vout") == wch["vout"])
        for item in vin.get("txinwitness", []):
            raw = bytes.fromhex(item)
            if len(raw) == 32 and hashlib.sha256(raw).hexdigest() == h:
                return raw.hex()
        return None

    def _lock_unspent(self, job):
        """The maker's lock, as this tower sees it (a blind tower only sees blocks)."""
        r = job["refund"]["lock"]
        out = self._rpc(job["refund"]["chain"])("gettxout", r["txid"], r["vout"], self.mode != "blind")
        return out is not None

    def _conf(self, chain, txid):
        try:
            return int(self._rpc(chain)("getrawtransaction", txid, True).get("confirmations", 0))
        except r.RpcError:
            return -1

    def _send(self, chain, raw):
        try:
            return "accepted", self._rpc(chain)("sendrawtransaction", raw)
        except r.RpcError as e:
            return "refused", str(e)[:150]

    def _level_raw(self, job, kind, lv, secret):
        """The transaction of one level, and its txid; a claim needs the secret."""
        if kind == "refund":
            return lv["raw"], lv["txid"]
        if job["long_chain"] == "btc":
            raw = self.w.core(cmd="btc_claim_finish", signature=lv["signature"], secret=secret, **lv["req"])["tx"]
            return raw, lv["txid"]
        fin = self.w.brpc("finalizepsbt", lv["psbt"], True, [secret])
        return fin["hex"], self.w.brpc("decoderawtransaction", fin["hex"])["txid"]

    def _ladder(self, job, kind, secret=None):
        """Send the next level that nodes take; step up while the last one is not confirmed."""
        chain = job["long_chain"] if kind == "claim" else job["refund"]["chain"]
        levels = job["levels"] if kind == "claim" else job["refund"]["levels"]
        ours = set(job["level_txids"]) | set((job.get("refund") or {}).get("txids", []))
        st = job.setdefault("st_" + kind, {"next": 0, "txid": None, "sent_at": None, "fee": None})
        tip = self._rpc(chain)("getblockcount")
        tries = []
        if st["txid"]:
            if self._conf(chain, st["txid"]) >= 1:
                job["done"] = kind
                return tries
            if MUTANT == "tower_no_bump" or tip - st["sent_at"] < BUMP_AFTER_BLOCKS:
                return tries
        while st["next"] < len(levels):
            lv = levels[st["next"]]
            st["next"] += 1
            try:
                raw, txid = self._level_raw(job, kind, lv, secret)
            except (CoreReject, r.RpcError) as e:
                tries.append({"kind": kind, "fee": lv["fee"], "result": f"build {e}"[:120]})
                continue
            if self.evil and kind == "claim":  # try to send the coins elsewhere: rewrite the output script
                spk_rpc = self._rpc(chain)
                if chain == "btc":
                    dest = lv["req"]["destination"]
                    evil = spk_rpc("getaddressinfo", spk_rpc("getnewaddress", "", "bech32", wallet="btc_alice"),
                                   wallet="btc_alice")["scriptPubKey"]
                    try:
                        self.w.core(cmd="btc_claim_finish", signature=lv["signature"], secret=secret,
                                    **dict(lv["req"], destination=evil))
                        core_says = "accepted"
                    except CoreReject as e:
                        core_says = str(e)
                    res = self._send(chain, raw.replace(dest, evil))
                    tries.append({"kind": kind, "fee": lv["fee"],
                                  "result": f"redirect: core {core_says}, node {res[0]}: {res[1][:90]}"})
                else:
                    spk = spk_rpc("validateaddress", job["dest"])["scriptPubKey"]
                    evil = spk_rpc("validateaddress", spk_rpc("getnewaddress", "", "p2mr", wallet="u_taker"))["scriptPubKey"]
                    res = self._send(chain, raw.replace(spk, evil))
                    tries.append({"kind": kind, "fee": lv["fee"], "result": f"redirect: node {res[0]}: {res[1][:90]}"})
                continue
            res = self._send(chain, raw)
            if res[0] == "accepted" or "already" in res[1]:
                tries.append({"kind": kind, "fee": lv["fee"], "result": f"accepted: {txid}"})
                st.update(txid=txid, sent_at=tip, fee=lv["fee"])
                break
            tries.append({"kind": kind, "fee": lv["fee"], "result": f"refused: {res[1][:110]}"})
            if "missingorspent" in res[1] or ("txn-mempool-conflict" in res[1] and kind == "claim"):
                # spent already: by one of our own transactions (another tower was first), or by something
                # else (rolled back and spent elsewhere, refunded, claimed): then this side is lost for it
                out = (job["funding"] if kind == "claim" else job["refund"]["lock"])
                hit = _spender(self._rpc(chain), out["txid"], out["vout"])
                if hit in ours:
                    st.update(txid=hit, sent_at=tip, fee=lv["fee"])
                else:
                    job["lost"] = hit or "funding gone"
                break
        return tries

    def poll(self):
        if MUTANT == "tower_off" or self.mode in ("down", "silent"):
            return self.report
        for job in self.jobs:
            if job["done"] or job.get("lost"):
                continue
            secret = self._secret(job)
            if secret:
                job["secret_seen"], job["secret"] = True, secret
            tries = []
            refund_allowed = (job.get("refund") and MUTANT != "tower_no_refund"
                              and not (job.get("secret_seen") and MUTANT != "tower_refund_after_secret"))
            if refund_allowed and job.get("refund") and (
                    self._rpc(job["refund"]["chain"])("getblockcount") >= job["refund"]["height"]
                    and self._lock_unspent(job) or job.get("refund_state")):
                job["refund_state"] = True
                tries = self._ladder(job, "refund")
            elif job.get("secret_seen"):
                tries = self._ladder(job, "claim", job["secret"])
            if tries or job["done"]:
                sent = {k: job[f"st_{k}"]["txid"] for k in ("claim", "refund") if job.get(f"st_{k}", {}).get("txid")}
                self.report.append({"tower": self.name, "tries": tries, "done": job["done"], "sent": sent,
                                    "lost": job.get("lost")})
        return self.report


# ---------------------------------------------------------------- scenarios
def received(w, chain, dest, wallet):
    if chain == "btc":
        addr = w.crpc("decodescript", dest)["address"] if len(dest) != 0 else None
        return sats(w.crpc("getreceivedbyaddress", addr, 1, wallet=wallet))
    return sats(w.brpc("getreceivedbyaddress", dest, 1, wallet=wallet))


def run(a):
    sys.path.insert(0, str(a.pylib))
    sys.path.insert(0, str(a.btx_tree / "contrib" / "swapnet"))
    from btx_swap.btxindex.broadcast import broadcast
    from btx_swap.btxindex.esplora import EsploraIndex, check_lock
    from btx_swap.btxindex.proof import make_branch
    from btx_swap.btxindex.quorum import LockRequest

    r.BTXD = str(a.bin / "btxd")
    r.BITCOIND = a.bin / "bitcoind"
    out = a.out
    out.mkdir(parents=True, exist_ok=True)
    scratch = Path(tempfile.mkdtemp(prefix="u2u_", dir=a.scratch))
    log = r.Log(out / "demo.log")
    procs = r.Procs(log)
    node = crpc = core = None
    servers = []
    res = {"status": "FAIL", "scenarios": {}, "started": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
    try:
        core = Core(a.core_native)
        res["core"] = core(cmd="version")
        node = r.BtxNode("btx", scratch, procs, log)
        brpc = node.rpc
        for wname in ("miner", "u_maker", "u_taker"):
            brpc("createwallet", wname)
        node.wallet = "miner"
        node.fund(10)
        for wname in ("u_maker", "u_taker"):
            brpc("generatetoaddress", 30, brpc("getnewaddress", "", "p2mr", wallet=wname))
        brpc("generatetoaddress", 101, brpc("getnewaddress", "", "p2mr", wallet="miner"))
        facts = r.bring_up_bitcoin(scratch, procs, log)
        crpc = r.BtxRPC(facts["port"], Path(facts["datadir"]))
        crpc("sendtoaddress", crpc("getnewaddress", "", "bech32", wallet="btc_bob"), "20", wallet="btc_alice")
        crpc("generatetoaddress", 1, crpc("getnewaddress", "", "bech32", wallet="btc_alice"))
        servers = [DemoEsplora(brpc, make_branch) for _ in range(2)]
        indexes = [EsploraIndex(f"http://127.0.0.1:{s.port}", f"op{i}", lab_loopback=True, timeout=10)
                   for i, s in enumerate(servers)]
        import socket
        with socket.socket() as sk:  # a port nothing listens on: an index that is down
            sk.bind(("127.0.0.1", 0))
            dead_port = sk.getsockname()[1]
        dead_ix = EsploraIndex(f"http://127.0.0.1:{dead_port}", "op_down", lab_loopback=True, timeout=10)
        sources = [BtcSource("btc_service_a", crpc), BtcSource("btc_service_b", crpc)]
        w = World(brpc, crpc, indexes, servers, sources, core,
                  {"broadcast": broadcast, "check_lock": check_lock, "LockRequest": LockRequest})
        res["versions"] = {"btxd": brpc("getnetworkinfo")["subversion"], "bitcoind": crpc("getnetworkinfo")["subversion"]}

        def scenario(name, fn):
            if a.only and not any(name.startswith(p) for p in a.only):
                return
            log(f"--- {name}")
            CURRENT["scenario"] = name
            t0 = time.time()
            try:
                info = fn()
                ok = bool(info.pop("pass"))
            except Exception as e:  # noqa: BLE001
                import traceback
                info, ok = {"error": repr(e)[:500], "trace": traceback.format_exc()[-1500:]}, False
            for s in servers:
                s.mode = "honest"
            for s in sources:
                s.mode = "honest"
            res["scenarios"][name] = dict(info, passed=ok, seconds=round(time.time() - t0, 1))
            log(f"{'PASS' if ok else 'FAIL'} {name} {json.dumps(info, default=str)[:600]}")

        def start(direction, tag):
            sw = Swap(w, direction, tag, scratch)
            terms = sw.accept(sw.offer())
            sw.handshake(terms)
            sw.taker_lock()
            w.mine(LEGS[direction]["long"][0], MIN_CONF[LEGS[direction]["long"][0]])
            return sw

        def lock_short_and_confirm(sw):
            sw.maker_lock()
            sc = LEGS[sw.direction]["short"][0]
            w.mine(sc, MIN_CONF[sc])
            return sw.maker_presign()

        def legs(d):
            return LEGS[d]["long"][0], LEGS[d]["short"][0]

        def lc_of(sw):
            return LEGS[sw.direction]["long"][0]

        def sc_of(sw):
            return LEGS[sw.direction]["short"][0]

        for d in ("btc_to_btx", "btx_to_btc"):
            lc, sc = legs(d)

            def rx(chain, dest, role):
                """Exactly what arrived at a destination (lab driver reads the receiving wallet)."""
                wallet = {("btc", "taker"): "btc_alice", ("btc", "maker"): "btc_bob",
                          ("btx", "taker"): "u_taker", ("btx", "maker"): "u_maker"}[(chain, role)]
                return received(w, chain, dest, wallet) if dest else 0

            def both_refund_exact(sw, short_funded):
                w.mine_to(sc_of(sw), sw.maker.s["short"]["refund_height"])
                m_back = sw.refund_short()
                w.mine(sc_of(sw), 1)
                w.mine_to(lc_of(sw), sw.taker.s["long"]["refund_height"])
                t_back = sw.refund_long()
                w.mine(lc_of(sw), 1)
                m_got = rx(sc_of(sw), m_back.get("dest"), "maker") if m_back["refunded"] else 0
                t_got = rx(lc_of(sw), t_back.get("dest"), "taker") if t_back["refunded"] else 0
                exact = (m_got == short_funded - FEE[sc_of(sw)] and t_got == AMOUNT[lc_of(sw)] - FEE[lc_of(sw)])
                return exact, {"maker_refund": m_got, "maker_expected": short_funded - FEE[sc_of(sw)],
                               "taker_refund": t_got, "taker_expected": AMOUNT[lc_of(sw)] - FEE[lc_of(sw)]}

            def s1(d=d, lc=lc, sc=sc):
                """All online: the maker reads the secret through its own sources and claims itself."""
                sw = start(d, f"s1_{d}")
                pkg = lock_short_and_confirm(sw)
                got = sw.taker_claim()
                mine = sw.maker_claim_online(pkg)
                w.mine(lc, 1)
                w.mine(sc, 1)
                maker_got = rx(lc, mine.get("dest"), "maker")
                taker_got = rx(sc, got["dest"], "taker")
                ok = (got["claimed"] and mine["claimed"] and maker_got == AMOUNT[lc] - mine["fee"]
                      and taker_got == AMOUNT[sc] - FEE[sc])
                return {"pass": ok, "taker_claim": got, "maker_claim": mine, "maker_received": maker_got,
                        "maker_expected": AMOUNT[lc] - mine.get("fee", 0), "taker_received": taker_got,
                        "taker_expected": AMOUNT[sc] - FEE[sc]}

            def s2(d=d, lc=lc, sc=sc, evil=False):
                sw = start(d, f"s2{'e' if evil else ''}_{d}")
                pkg = lock_short_and_confirm(sw)
                towers = ([Watchtower("evil", w, evil=True)] if evil else []) + [Watchtower("A", w), Watchtower("B", w)]
                for t in towers:
                    t.take(pkg)
                # the maker goes offline now; the taker claims and reveals the secret
                got = sw.taker_claim()
                reports = [t.poll() for t in towers]
                w.mine(lc, 1)
                w.mine(sc, 1)
                maker_got = rx(lc, pkg["dest"], "maker")
                taker_got = rx(sc, got["dest"], "taker")
                accepted = [(t["tower"], x["fee"]) for rep in reports for t in rep for x in t["tries"]
                            if x["result"].startswith("accepted")]
                fee = accepted[0][1] if accepted else None
                first_level_refused = all(not x["result"].startswith("accepted")
                                          for rep in reports for t in rep for x in t["tries"]
                                          if x["fee"] == FEE_LEVELS[lc][0])
                claim_txids = sorted({x["result"].split(": ", 1)[1] for rep in reports for t in rep for x in t["tries"]
                                      if x["result"].startswith("accepted")})
                # both towers may send the same claim: the node answers its txid again; one claim, one payment
                ok = (got["claimed"] and len(claim_txids) == 1 and len({f for _, f in accepted}) == 1
                      and maker_got == AMOUNT[lc] - fee and taker_got == AMOUNT[sc] - FEE[sc])
                info = {"taker_claim": got, "towers": reports, "accepted": accepted, "claim_txids": claim_txids,
                        "maker_received": maker_got, "maker_expected": AMOUNT[lc] - (fee or 0),
                        "taker_received": taker_got, "first_fee_level_refused": first_level_refused}
                if evil:
                    evil_tries = reports[0][0]["tries"]
                    info["evil_refused"] = bool(evil_tries) and all(
                        "redirect" in x["result"] and "refused" in x["result"] and "accepted" not in x["result"]
                        and (lc != "btc" or "BTC_SIGNATURE" in x["result"]) for x in evil_tries)
                    ok = ok and info["evil_refused"] and all(t != "evil" for t, _ in accepted)
                info["pass"] = ok
                return info

            def s2m(d=d, lc=lc, sc=sc):
                """Gegenprobe: the maker is offline and has no watchtower."""
                sw = start(d, f"s2m_{d}")
                lock_short_and_confirm(sw)
                got = sw.taker_claim()
                w.mine(sc, 1)
                w.mine_to(lc, sw.taker.s["long"]["refund_height"])
                back = sw.refund_long()
                w.mine(lc, 1)
                taker_short = rx(sc, got["dest"], "taker")
                taker_long = rx(lc, back.get("dest"), "taker") if back["refunded"] else 0
                ok = (got["claimed"] and back["refunded"] and taker_long == AMOUNT[lc] - FEE[lc]
                      and taker_short == AMOUNT[sc] - FEE[sc])
                return {"pass": ok, "taker_claim": got, "taker_refund_long": back, "taker_short_received": taker_short,
                        "taker_long_back": taker_long, "taker_got_both": ok,
                        "meaning": "without a watchtower an offline maker loses its side"}

            def s3(d=d, lc=lc, sc=sc):
                """The maker never locks (also S10: the taker locked first and loses only time and a fee)."""
                sw = start(d, f"s3_{d}")
                early = sw.refund_long()
                w.mine_to(lc, sw.taker.s["long"]["refund_height"])
                back = sw.refund_long()
                w.mine(lc, 1)
                got = rx(lc, back.get("dest"), "taker") if back["refunded"] else 0
                ok = (not early["refunded"]) and back["refunded"] and got == AMOUNT[lc] - FEE[lc]
                return {"pass": ok, "refund_before_height": early, "refund": back, "taker_back": got,
                        "taker_lost": AMOUNT[lc] - got}

            def s4(d=d, lc=lc, sc=sc):
                """The taker never claims: both refund exactly, the secret stays secret."""
                sw = start(d, f"s4_{d}")
                pkg = lock_short_and_confirm(sw)
                tower = Watchtower("A", w)
                tower.take(pkg)
                exact, amounts = both_refund_exact(sw, AMOUNT[sc])
                rep = tower.poll()
                secret_seen = sw.maker_secret()[0]
                ok = exact and not rep and secret_seen is None
                return dict(amounts, **{"pass": ok, "tower_saw_secret": bool(rep), "maker_saw_secret": bool(secret_seen)})

            def s5(d=d, lc=lc, sc=sc):
                """A lying index or service, on each side; the swap goes on once the reads agree again."""
                sw = Swap(w, d, f"s5_{d}", scratch)
                terms = sw.accept(sw.offer())
                sw.handshake(terms)
                sw.taker_lock()
                w.mine(lc, MIN_CONF[lc])
                # 1. the maker's read of the long lock is lied to
                if lc == "btc":
                    sources[1].mode = "fake_funding"
                else:
                    servers[1].mode = "forge_merkle"
                try:
                    sw.maker_lock()
                    maker_refused = None
                except Refused as e:
                    maker_refused = str(e)
                sources[1].mode = servers[1].mode = "honest"
                pkg = lock_short_and_confirm(sw)
                # 2. the taker's read of the short lock is lied to
                if sc == "btc":
                    sources[0].mode = "fake_funding"
                else:
                    servers[0].mode = "other_tx"
                    servers[0].other_hex = brpc("getrawtransaction", sw.taker.s["long"]["lock_txid"] if lc == "btx"
                                                else brpc("getblock", brpc("getbestblockhash"))["tx"][0], False)
                try:
                    sw.taker_claim()
                    taker_refused = None
                except Refused as e:
                    taker_refused = str(e)
                sources[0].mode = servers[0].mode = "honest"
                got = sw.taker_claim()
                # 3. one of the maker's sources hands it a false secret: only the hash decides, the other source
                # is enough
                if sc == "btc":
                    sources[0].mode = "fake_witness"
                else:
                    servers[0].mode = "fake_witness"
                try:
                    mine = sw.maker_claim_online(pkg)
                except (CoreReject, r.RpcError) as e:  # a claim built with a false secret
                    mine = {"claimed": False, "why": f"{e!r}"[:120]}
                sources[0].mode = servers[0].mode = "honest"
                w.mine(lc, 1)
                w.mine(sc, 1)
                maker_got = rx(lc, mine.get("dest"), "maker")
                taker_got = rx(sc, got["dest"], "taker")
                ok = (bool(maker_refused) and bool(taker_refused) and got["claimed"] and mine["claimed"]
                      and mine["secret_from"] != (sources[0].name if sc == "btc" else "op0")
                      and maker_got == AMOUNT[lc] - mine["fee"] and taker_got == AMOUNT[sc] - FEE[sc])
                return {"pass": ok, "maker_refused": maker_refused, "taker_refused": taker_refused,
                        "then_claim": got["claimed"], "maker_secret_from": mine.get("secret_from"),
                        "maker_seen": mine.get("seen"), "maker_received": maker_got, "taker_received": taker_got}

            def s6(d=d, lc=lc, sc=sc):
                """Both apps restart between every step: only their files and key stores."""
                sw = Swap(w, d, f"s6_{d}", scratch)
                terms = sw.accept(sw.offer())
                sw.reload()
                sw.handshake(terms)
                sw.reload()
                sw.taker_lock()
                w.mine(lc, MIN_CONF[lc])
                sw.reload()
                sw.maker_lock()
                w.mine(sc, MIN_CONF[sc])
                sw.reload()
                pkg = sw.maker_presign()
                sw.reload()
                got = sw.taker_claim()
                sw.reload()
                mine = sw.maker_claim_online(pkg)
                w.mine(lc, 1)
                w.mine(sc, 1)
                maker_got = rx(lc, mine.get("dest"), "maker")
                taker_got = rx(sc, got["dest"], "taker")
                ok = (got["claimed"] and mine["claimed"] and maker_got == AMOUNT[lc] - mine["fee"]
                      and taker_got == AMOUNT[sc] - FEE[sc])
                return {"pass": ok, "restarts": sum(1 for x in sw.log if x.startswith("restart")),
                        "maker_received": maker_got, "taker_received": taker_got}

            def s7(d=d, lc=lc, sc=sc):
                """The maker locks too little: the taker does not claim; both refund exactly."""
                sw = start(d, f"s7_{d}")
                sw.maker_lock(amount=AMOUNT[sc] // 2)
                w.mine(sc, MIN_CONF[sc])
                try:
                    sw.taker_claim()
                    refused = None
                except Refused as e:
                    refused = str(e)
                exact, amounts = both_refund_exact(sw, AMOUNT[sc] // 2)
                return dict(amounts, **{"pass": bool(refused) and exact, "taker_refused": refused})

            def s8(d=d, lc=lc, sc=sc):
                """The taker would claim too late: its deadline rule refuses; both refund exactly. Presigning
                that late is refused as well."""
                sw = start(d, f"s8_{d}")
                lock_short_and_confirm(sw)
                w.mine_to(sc, sw.taker.s["short"]["refund_height"] - CLAIM_MARGIN[sc] + 1)
                try:
                    sw.taker_claim()
                    refused = None
                except Refused as e:
                    refused = str(e)
                # the long leg near its refund: the maker may not presign any more
                w.mine_to(lc, sw.maker.s["long"]["refund_height"] - PRESIGN_MARGIN[lc])
                try:
                    sw.maker_presign(fresh=True)
                    presign_late = None
                except Refused as e:
                    presign_late = str(e)
                # btxd's native min_refund_margin alone (wallet rule skipped) refuses the same on the BTX leg
                native = {}
                native_ok = True
                if sc == "btx":
                    try:
                        sw.taker_claim(native_only=True)
                        native["claim"] = None
                    except r.RpcError as e:
                        native["claim"] = str(e)[:300]
                    native_ok = bool(native["claim"]) and "inside min_refund_margin" in native["claim"]
                if lc == "btx":
                    try:
                        sw.maker_presign(fresh=True, native_only=True)
                        native["presign"] = None
                    except r.RpcError as e:
                        native["presign"] = str(e)[:300]
                    native_ok = native_ok and bool(native["presign"]) and "inside min_refund_margin" in native["presign"]
                exact, amounts = both_refund_exact(sw, AMOUNT[sc])
                ok = (bool(refused) and refused.startswith("DEADLINE") and presign_late == "PRESIGN_REFUND_NEAR"
                      and native_ok and exact)
                return dict(amounts, **{"pass": ok, "taker_refused": refused, "presign_late": presign_late,
                                        "native_min_refund_margin": native})

            # ---------------- reorgs (invalidateblock; an attacker mines with generateblock) ----------------
            def rpc_of(chain):
                return brpc if chain == "btx" else crpc

            def conf(chain, txid):
                try:
                    return int(rpc_of(chain)("getrawtransaction", txid, True).get("confirmations", 0))
                except r.RpcError:
                    return -1  # gone (conflicted or never known)

            def reorg_out(chain, txid):
                """Roll back the block that holds txid and everything above it; its transactions go back to
                the mempool. Returns the depth of the reorg in blocks."""
                rpc = rpc_of(chain)
                d = rpc("getrawtransaction", txid, True)
                h = rpc("getblockheader", d["blockhash"])["height"]
                depth = w.tip(chain) - h + 1
                rpc("invalidateblock", d["blockhash"])
                w.fresh.add(chain)
                return depth

            def mine_only(chain, raws, to_height=None):
                """A miner that chooses what goes in: generateblock with exactly these transactions."""
                rpc = rpc_of(chain)
                addr = (rpc("getnewaddress", "", "p2mr", wallet="miner") if chain == "btx"
                        else rpc("getnewaddress", "", "bech32", wallet="btc_alice"))  # never the rolled-back block
                w.fresh.discard(chain)
                if to_height is not None:
                    while w.tip(chain) < to_height:
                        rpc("generateblock", addr, [])
                if raws:
                    rpc("generateblock", addr, raws)

            def resend(chain, raw):
                """The wallet's rule: send its claim again until it is deep enough (idempotent)."""
                if chain == "btx":
                    sent = w.bx["broadcast"](indexes, raw)
                    return sent.accepted, [x.outcome for x in sent.results]
                return btc_send(sources, raw)

            def r1(d=d, lc=lc, sc=sc):
                """The taker's claim is rolled back; the wallet sends it again; both are paid exactly."""
                sw = start(d, f"r1_{d}")
                pkg = lock_short_and_confirm(sw)
                got = sw.taker_claim()
                w.mine(sc, 1)
                mine = sw.maker_claim_online(pkg)
                w.mine(lc, 1)
                depth = reorg_out(sc, got["txid"])
                after_reorg = conf(sc, got["txid"])
                again = resend(sc, got["raw"])
                w.mine(sc, 2)
                maker_got = rx(lc, mine.get("dest"), "maker")
                taker_got = rx(sc, got["dest"], "taker")
                ok = (after_reorg == 0 and conf(sc, got["txid"]) >= 1 and mine["claimed"]
                      and maker_got == AMOUNT[lc] - mine["fee"] and taker_got == AMOUNT[sc] - FEE[sc])
                return {"pass": ok, "reorg_depth": depth, "claim_conf_after_reorg": after_reorg, "resend": again,
                        "claim_conf_end": conf(sc, got["txid"]), "maker_received": maker_got, "taker_received": taker_got}

            def r2(d=d, lc=lc, sc=sc):
                """The maker's claim is rolled back; it sends it again; both are paid exactly."""
                sw = start(d, f"r2_{d}")
                pkg = lock_short_and_confirm(sw)
                got = sw.taker_claim()
                w.mine(sc, 1)
                mine = sw.maker_claim_online(pkg)
                w.mine(lc, 1)
                depth = reorg_out(lc, mine["txid"])
                after_reorg = conf(lc, mine["txid"])
                again = resend(lc, mine["raw"])
                w.mine(lc, 2)
                maker_got = rx(lc, mine.get("dest"), "maker")
                taker_got = rx(sc, got["dest"], "taker")
                ok = (after_reorg == 0 and conf(lc, mine["txid"]) >= 1
                      and maker_got == AMOUNT[lc] - mine["fee"] and taker_got == AMOUNT[sc] - FEE[sc])
                return {"pass": ok, "reorg_depth": depth, "claim_conf_after_reorg": after_reorg, "resend": again,
                        "maker_received": maker_got, "taker_received": taker_got}

            def r3(d=d, lc=lc, sc=sc):
                """The taker's lock is rolled back before the maker locks: the maker waits, then goes on."""
                sw = Swap(w, d, f"r3_{d}", scratch)
                sw.handshake(sw.accept(sw.offer()))
                sw.taker_lock()
                w.mine(lc, MIN_CONF[lc])
                depth = reorg_out(lc, sw.taker.s["long"]["lock_txid"])
                try:
                    sw.maker_lock()
                    refused = None
                except Refused as e:
                    refused = str(e)
                w.mine(lc, MIN_CONF[lc])  # the lock comes back from the mempool
                pkg = lock_short_and_confirm(sw)
                got = sw.taker_claim()
                mine = sw.maker_claim_online(pkg)
                w.mine(lc, 1)
                w.mine(sc, 1)
                maker_got = rx(lc, mine.get("dest"), "maker")
                taker_got = rx(sc, got["dest"], "taker")
                ok = (bool(refused) and mine["claimed"] and maker_got == AMOUNT[lc] - mine["fee"]
                      and taker_got == AMOUNT[sc] - FEE[sc])
                return {"pass": ok, "reorg_depth": depth, "maker_refused": refused, "maker_received": maker_got,
                        "taker_received": taker_got}

            def r4(d=d, lc=lc, sc=sc):
                """Gegenprobe (attack on the taker): the taker claims at the last allowed moment; a miner who
                works with the maker rolls the claim back and mines the maker's refund instead. The taker loses
                its side if the reorg is as deep as the claim margin."""
                sw = start(d, f"r4_{d}")
                pkg = lock_short_and_confirm(sw)
                tower = Watchtower("A", w)
                tower.take(pkg)
                w.mine_to(sc, sw.taker.s["short"]["refund_height"] - CLAIM_MARGIN[sc])
                got = sw.taker_claim()  # exactly CLAIM_MARGIN blocks left: still allowed
                w.mine(sc, 1)
                tower.poll()  # the secret is public: the maker's long-leg claim goes out
                w.mine(lc, 1)
                claim_height = rpc_of(sc)("getblockheader", rpc_of(sc)("getrawtransaction", got["txid"], True)["blockhash"])["height"]
                depth = reorg_out(sc, got["txid"])
                mine_only(sc, [], to_height=sw.maker.s["short"]["refund_height"])
                refund = sw.refund_short(send=False)
                mine_only(sc, [refund["raw"]])
                w.mine(sc, 1)
                again = resend(sc, got["raw"])
                maker_short = rx(sc, refund["dest"], "maker")
                maker_long = rx(lc, pkg["dest"], "maker")
                taker_short = rx(sc, got["dest"], "taker")
                lost = conf(sc, got["txid"]) <= 0 and taker_short == 0 and maker_short > 0 and maker_long > 0
                # the attacker rolled back `depth` blocks and then had to make every block itself, without the
                # claim, from the claim's height up to the block that holds the refund
                attacker_blocks = sw.maker.s["short"]["refund_height"] + 1 - claim_height + 1
                return {"pass": lost, "outcome": "taker lost its side" if lost else "attack failed",
                        "reorg_depth_blocks": depth, "attacker_blocks": attacker_blocks,
                        "attacker_minutes": attacker_blocks * SPACING[sc] // 60,
                        "claim_margin_blocks": CLAIM_MARGIN[sc], "taker_resend_after": again,
                        "maker_short_refund": maker_short, "maker_long_claim": maker_long, "taker_short": taker_short}

            def r5(d=d, lc=lc, sc=sc):
                """Gegenprobe (attack on the maker): after the maker locked, the taker rolls its own lock back
                and spends the coins elsewhere in the new chain. The maker loses its side if the reorg is as
                deep as its confirmations rule."""
                sw = start(d, f"r5_{d}")
                pkg = lock_short_and_confirm(sw)
                tower = Watchtower("A", w)
                tower.take(pkg)
                got = sw.taker_claim()
                w.mine(sc, 1)
                lock = sw.taker.s["long"]["lock_txid"]
                lock_conf = conf(lc, lock)
                depth = reorg_out(lc, lock)
                rpc, wal = (crpc, "btc_alice") if lc == "btc" else (brpc, "u_taker")
                dec = rpc("getrawtransaction", lock, True)
                fee = sats(rpc("getmempoolentry", lock)["fees"]["base"])
                total = sum(sats(o["value"]) for o in dec["vout"]) + fee
                back = rpc("getnewaddress", "", "bech32" if lc == "btc" else "p2mr", wallet=wal)
                raw = rpc("createrawtransaction", [{"txid": i["txid"], "vout": i["vout"]} for i in dec["vin"]],
                          [{back: coins(total - 2 * fee - 10_000)}])
                signed = rpc("signrawtransactionwithwallet", raw, wallet=wal)["hex"]
                mine_only(lc, [signed])
                w.mine(lc, MIN_CONF[lc])
                rep = tower.poll()
                taker_short = rx(sc, got["dest"], "taker")
                lock_gone = conf(lc, lock) <= 0
                # the tower must not report "done": it must see that its claim cannot happen any more
                lost = (lock_gone and taker_short == AMOUNT[sc] - FEE[sc] and bool(rep) and not rep[-1]["done"]
                        and bool(rep[-1].get("lost")))
                return {"pass": lost, "outcome": "maker lost its side" if lost else "attack failed",
                        "lock_conf_at_attack": lock_conf, "reorg_depth_blocks": depth,
                        "reorg_depth_minutes": depth * SPACING[lc] // 60, "min_conf": MIN_CONF[lc],
                        "taker_short": taker_short, "tower": rep}

            # ---------------- Jpp's tower cases (#706 group, 13.12.2026) ----------------
            def towers_for(tag, down_first=False, mode="normal"):
                return [Watchtower(f"A_{tag}", w, mode="down" if down_first else mode), Watchtower(f"B_{tag}", w, mode=mode)]

            def begin(d, tag, towers):
                sw = Swap(w, d, tag, scratch)
                sw.towers = towers
                sw.handshake(sw.accept(sw.offer()))
                sw.taker_lock()
                w.mine(LEGS[d]["long"][0], MIN_CONF[LEGS[d]["long"][0]])
                sw.maker_lock()
                w.mine(LEGS[d]["short"][0], MIN_CONF[LEGS[d]["short"][0]])
                return sw, sw.maker.s["package"]

            def poll_all(towers):
                return [t.poll() for t in towers]

            def j1(d=d, lc=lc, sc=sc, down_first=False, claim_only=False):
                """Maker offline. The taker skips its claim, refunds its own lock after the long timer, then
                claims the maker's lock. Pass: a tower's refund confirmed after the short timer, so that claim
                fails. With claim-only towers (J1M, the old towers) the maker loses instead."""
                tw = towers_for(f"j1{'m' if claim_only else ''}{'d' if down_first else ''}_{d}", down_first,
                                "claim_only" if claim_only else "normal")
                sw, pkg = begin(d, f"j1{'m' if claim_only else ''}{'d' if down_first else ''}_{d}", tw)
                w.mine_to(sc, sw.maker.s["short"]["refund_height"])
                poll_all(tw)
                w.mine(sc, 1)
                poll_all(tw)
                w.mine_to(lc, sw.taker.s["long"]["refund_height"])
                t_back = sw.refund_long()
                w.mine(lc, 1)
                try:
                    late = sw.taker_claim(force=True)
                except (Refused, r.RpcError, CoreReject) as e:
                    late = {"claimed": False, "error": str(e)[:120]}
                w.mine(sc, 1)
                maker_refund = rx(sc, pkg["refund"]["dest"] if sc == "btx" else
                                  crpc("validateaddress", pkg["refund"]["dest"])["scriptPubKey"], "maker")
                taker_long = rx(lc, t_back.get("dest"), "taker") if t_back.get("refunded") else 0
                taker_short = rx(sc, late.get("dest"), "taker") if late.get("claimed") else 0
                fee = next((x["fee"] for rep in [t.report for t in tw] for e in rep for x in e["tries"]
                            if x["kind"] == "refund" and x["result"].startswith("accepted")), None)
                if claim_only:
                    ok = maker_refund == 0 and late.get("claimed") and taker_short == AMOUNT[sc] - FEE[sc] \
                        and taker_long == AMOUNT[lc] - FEE[lc]
                    outcome = "maker lost its side (claim-only towers)" if ok else "unexpected"
                else:
                    ok = (fee is not None and maker_refund == AMOUNT[sc] - fee and not late.get("claimed")
                          and taker_long == AMOUNT[lc] - FEE[lc])
                    outcome = "tower refunded the maker; the taker's late claim failed" if ok else "unexpected"
                return {"pass": bool(ok), "outcome": outcome, "maker_refund": maker_refund, "refund_fee": fee,
                        "taker_late_claim": late, "taker_long_back": taker_long, "taker_short": taker_short,
                        "towers": [t.report for t in tw]}

            def j2(d=d, lc=lc, sc=sc, down_first=False):
                """The secret is only in the mempool. Pass: a tower claims at once, before any block."""
                tw = towers_for(f"j2{'d' if down_first else ''}_{d}", down_first)
                sw, pkg = begin(d, f"j2{'d' if down_first else ''}_{d}", tw)
                got = sw.taker_claim()
                in_block = conf(sc, got["txid"])
                poll_all(tw)
                sent = [e["sent"].get("claim") for t in tw for e in t.report if e["sent"].get("claim")]
                tower_conf_before = conf(lc, sent[0]) if sent else None
                w.mine(lc, 1)
                w.mine(sc, 1)
                poll_all(tw)
                maker_got = rx(lc, pkg["dest"], "maker")
                fee = next((x["fee"] for t in tw for e in t.report for x in e["tries"]
                            if x["kind"] == "claim" and x["result"].startswith("accepted")), None)
                ok = (in_block == 0 and bool(sent) and tower_conf_before == 0 and fee is not None
                      and maker_got == AMOUNT[lc] - fee)
                return {"pass": ok, "taker_claim_conf_when_tower_acted": in_block, "tower_claim_conf_before_block":
                        tower_conf_before, "maker_received": maker_got, "towers": [t.report for t in tw]}

            def j3(d=d, lc=lc, sc=sc, down_first=False):
                """Maker offline, secret seen, the short timer passes before the taker's claim confirms.
                Part 1: a tower that saw the claim sends no refund; both claims confirm. Part 2: a tower
                that never saw it (blind to the mempool) refunds; the outcome is recorded (best effort). Part 3: towers that
                saw the secret in a block that a reorg then takes away send no refund (Jpp's rule alone)."""
                # part 1
                tw = towers_for(f"j3a{'d' if down_first else ''}_{d}", down_first)
                sw, pkg = begin(d, f"j3a{'d' if down_first else ''}_{d}", tw)
                w.mine_to(sc, sw.taker.s["short"]["refund_height"] - CLAIM_MARGIN[sc])
                got = sw.taker_claim()
                mine_only(sc, [], to_height=sw.maker.s["short"]["refund_height"] + 1)  # the claim waits
                poll_all(tw)
                refunds_sent = [x for t in tw for e in t.report for x in e["tries"] if x["kind"] == "refund"]
                w.mine(sc, 1)
                w.mine(lc, 1)
                poll_all(tw)
                p1 = (not refunds_sent and conf(sc, got["txid"]) >= 1
                      and rx(lc, pkg["dest"], "maker") > 0 and rx(sc, got["dest"], "taker") == AMOUNT[sc] - FEE[sc])
                # part 2: one tower that saw it, one that is blind to the mempool
                tw2 = [Watchtower(f"A_j3b_{d}", w), Watchtower(f"B_j3b_{d}", w, mode="blind")]
                sw2, pkg2 = begin(d, f"j3b{'d' if down_first else ''}_{d}", tw2)
                w.mine_to(sc, sw2.taker.s["short"]["refund_height"] - CLAIM_MARGIN[sc])
                got2 = sw2.taker_claim()
                mine_only(sc, [], to_height=sw2.maker.s["short"]["refund_height"] + 1)
                poll_all(tw2)
                a_refunds = [x for e in tw2[0].report for x in e["tries"] if x["kind"] == "refund"]
                b_refund = [x for e in tw2[1].report for x in e["tries"] if x["kind"] == "refund"]
                w.mine(sc, 1)
                w.mine(lc, 1)
                poll_all(tw2)
                claim_conf = conf(sc, got2["txid"])
                outcome = ("blind tower's refund replaced the taker's claim: taker lost its side"
                           if claim_conf <= 0 else "the taker's claim held (refund levels could not outbid it)")
                p2 = not a_refunds and bool(b_refund)
                # part 3: towers that only see blocks saw the secret in a block; a reorg takes that block away,
                # the claim waits in the mempool again and the short timer passes. Only Jpp's rule (no refund
                # once the secret was seen) keeps them from refunding: to them the lock looks unspent.
                tag3 = f"j3c{'d' if down_first else ''}_{d}"
                tw3 = [Watchtower(f"A_{tag3}", w, mode="down" if down_first else "blind"),
                       Watchtower(f"B_{tag3}", w, mode="blind")]
                sw3, pkg3 = begin(d, tag3, tw3)
                w.mine_to(sc, sw3.taker.s["short"]["refund_height"] - CLAIM_MARGIN[sc])
                got3 = sw3.taker_claim()
                mine_only(sc, [got3["raw"]])
                poll_all(tw3)
                seen3 = all(j.get("secret_seen") for t in tw3 if t.mode != "down" for j in t.jobs)
                depth3 = reorg_out(sc, got3["txid"])
                mine_only(sc, [], to_height=sw3.maker.s["short"]["refund_height"] + 1)
                poll_all(tw3)
                refunds3 = [x for t in tw3 for e in t.report for x in e["tries"] if x["kind"] == "refund"]
                w.mine(sc, 1)
                w.mine(lc, 1)
                poll_all(tw3)
                p3 = (seen3 and not refunds3 and conf(sc, got3["txid"]) >= 1
                      and rx(lc, pkg3["dest"], "maker") > 0 and rx(sc, got3["dest"], "taker") == AMOUNT[sc] - FEE[sc])
                return {"pass": p1 and p2 and p3, "part1_ok": p1, "part1_refunds_sent": refunds_sent, "part2_outcome": outcome,
                        "part2_tower_A_refunds": a_refunds, "part2_blind_tower_tries": b_refund,
                        "part3_ok": p3, "part3_secret_seen": seen3, "part3_reorg_depth": depth3,
                        "part3_refunds_sent": refunds3}

            def j4(d=d, lc=lc, sc=sc, down_first=False):
                """Fee ladder: the first level is below the relay minimum, a later one does not get into a
                block, the next replaces it. Pass: the claim confirms before the long timer."""
                tw = towers_for(f"j4{'d' if down_first else ''}_{d}", down_first)
                sw, pkg = begin(d, f"j4{'d' if down_first else ''}_{d}", tw)
                sw.taker_claim()
                poll_all(tw)                 # level 1 refused, level 2 sent
                mine_only(lc, [], to_height=w.tip(lc) + 1)  # a block without the tower's claim
                poll_all(tw)                 # level 3 replaces level 2
                w.mine(lc, 1)
                w.mine(sc, 1)
                poll_all(tw)
                tries = [x for t in tw for e in t.report for x in e["tries"] if x["kind"] == "claim"]
                accepted = [x for x in tries if x["result"].startswith("accepted")]
                top = accepted[-1] if accepted else None
                top_txid = top["result"].split(": ", 1)[1] if top else None
                maker_got = rx(lc, pkg["dest"], "maker")
                ok = (len({x["fee"] for x in accepted}) >= 2 and top and top["fee"] == FEE_LEVELS[lc][-1]
                      and conf(lc, top_txid) >= 1 and w.tip(lc) < sw.taker.s["long"]["refund_height"]
                      and maker_got == AMOUNT[lc] - top["fee"])
                return {"pass": bool(ok), "claim_tries": tries, "confirmed_level": top and top["fee"],
                        "maker_received": maker_got}

            def j6(d=d, lc=lc, sc=sc):
                """One tower does not confirm it holds claim and refund. Pass: the maker does not send its lock."""
                tw = [Watchtower(f"A_j6_{d}", w), Watchtower(f"S_j6_{d}", w, mode="silent")]
                sw = Swap(w, d, f"j6_{d}", scratch)
                sw.towers = tw
                sw.handshake(sw.accept(sw.offer()))
                sw.taker_lock()
                w.mine(lc, MIN_CONF[lc])
                try:
                    sw.maker_lock()
                    refused = None
                except Refused as e:
                    refused = str(e)
                pending = sw.maker.s["package"]["refund"]["lock"]["txid"]
                try:
                    rpc_of(sc)("getrawtransaction", pending)
                    lock_seen = True
                except r.RpcError:
                    lock_seen = False
                ok = bool(refused) and refused.startswith("TOWERS_UNCONFIRMED") and not lock_seen
                return {"pass": ok, "maker_refused": refused, "lock_on_network": lock_seen}

            def j7(d=d, lc=lc, sc=sc):
                """The maker bumps the fee of its lock after the refund is signed. Pass: the wallet refuses,
                or signs the refund again and waits for the towers again; the towers' refund then matches the
                lock that confirms and brings the maker's coins back."""
                tw = towers_for(f"j7_{d}")
                sw = Swap(w, d, f"j7_{d}", scratch)
                sw.towers = tw
                sw.handshake(sw.accept(sw.offer()))
                sw.taker_lock()
                w.mine(lc, MIN_CONF[lc])
                first = sw.maker_lock()
                try:
                    sw.maker_bump_lock(resign=False)
                    plain = "bumped without signing again"
                except Refused as e:
                    plain = str(e)
                second = sw.maker_bump_lock(resign=True)
                w.mine(sc, MIN_CONF[sc])
                confirmed = conf(sc, second)
                w.mine_to(sc, sw.maker.s["short"]["refund_height"])
                poll_all(tw)
                w.mine(sc, 1)
                poll_all(tw)
                pkg = sw.maker.s["package"]
                dest = pkg["refund"]["dest"] if sc == "btx" else crpc("validateaddress", pkg["refund"]["dest"])["scriptPubKey"]
                back = rx(sc, dest, "maker")
                fee = next((x["fee"] for t in tw for e in t.report for x in e["tries"]
                            if x["kind"] == "refund" and x["result"].startswith("accepted")), None)
                ok = (plain.startswith("LOCK_PINNED") and second != first and confirmed >= 1
                      and fee is not None and back == AMOUNT[sc] - fee)
                return {"pass": ok, "plain_bump": plain, "first_lock": first, "bumped_lock": second,
                        "bumped_conf": confirmed, "maker_refund": back}

            def j8(d=d, lc=lc, sc=sc, refund=True):
                """Jarek's v1: an always-on maker and no towers. The taker skips its claim, refunds its own
                lock after the long timer, then claims the maker's lock. Pass: the maker checked in after the
                short timer and refunded its lock, so that claim fails. J8M: a maker that only claims loses."""
                tag = f"j8{'' if refund else 'm'}_{d}"
                sw = Swap(w, d, tag, scratch)
                sw.towers, sw.min_tower_acks = [], 0
                sw.handshake(sw.accept(sw.offer()))
                sw.taker_lock()
                w.mine(lc, MIN_CONF[lc])
                sw.maker_lock()
                w.mine(sc, MIN_CONF[sc])
                early = sw.maker_watch(refund=refund)  # before the short timer: nothing to do
                w.mine_to(sc, sw.maker.s["short"]["refund_height"])
                act = sw.maker_watch(refund=refund)
                w.mine(sc, 1)
                w.mine_to(lc, sw.taker.s["long"]["refund_height"])
                t_back = sw.refund_long()
                w.mine(lc, 1)
                try:
                    late = sw.taker_claim(force=True)
                except (Refused, r.RpcError, CoreReject) as e:
                    late = {"claimed": False, "error": str(e)[:120]}
                w.mine(sc, 1)
                maker_back = rx(sc, act.get("dest"), "maker") if act.get("refunded") else 0
                taker_long = rx(lc, t_back.get("dest"), "taker") if t_back.get("refunded") else 0
                taker_short = rx(sc, late.get("dest"), "taker") if late.get("claimed") else 0
                if refund:
                    ok = (early["action"] == "wait" and act["action"] == "refund"
                          and maker_back == AMOUNT[sc] - FEE[sc] and not late.get("claimed")
                          and taker_long == AMOUNT[lc] - FEE[lc])
                    outcome = "maker refunded its lock itself; the taker's late claim failed" if ok else "unexpected"
                else:
                    ok = (maker_back == 0 and late.get("claimed") and taker_short == AMOUNT[sc] - FEE[sc]
                          and taker_long == AMOUNT[lc] - FEE[lc])
                    outcome = "maker lost its side (it only claims)" if ok else "unexpected"
                return {"pass": bool(ok), "outcome": outcome, "maker_before_timer": early, "maker_after_timer": act,
                        "maker_refund": maker_back, "taker_late_claim": late, "taker_long_back": taker_long,
                        "taker_short": taker_short}

            def i1(d=d, lc=lc, sc=sc):
                """Three indexes, two must agree, one is down the whole time. Pass: the swap completes as in
                S1 with exact amounts, and the wallets never had to ask again."""
                old, n0 = w.indexes, len(INDEX_RETRIES)
                w.indexes = [indexes[0], indexes[1], dead_ix]
                try:
                    sw = start(d, f"i1_{d}")
                    pkg = lock_short_and_confirm(sw)
                    got = sw.taker_claim()
                    mine = sw.maker_claim_online(pkg)
                finally:
                    w.indexes = old
                w.mine(lc, 1)
                w.mine(sc, 1)
                maker_got = rx(lc, mine.get("dest"), "maker")
                taker_got = rx(sc, got["dest"], "taker")
                ok = (got["claimed"] and mine["claimed"] and maker_got == AMOUNT[lc] - mine["fee"]
                      and taker_got == AMOUNT[sc] - FEE[sc] and len(INDEX_RETRIES) == n0)
                return {"pass": ok, "indexes": ["op0", "op1", "op_down"], "maker_received": maker_got,
                        "maker_expected": AMOUNT[lc] - mine.get("fee", 0), "taker_received": taker_got,
                        "taker_expected": AMOUNT[sc] - FEE[sc], "maker_secret_seen": mine.get("seen")}

            def i1m(d=d, lc=lc, sc=sc):
                """Gegenprobe: only two indexes, and one goes down after the taker locked. Pass: the maker
                does not lock (the swap stalls, safely), and the taker gets its lock back exactly."""
                sw = start(d, f"i1m_{d}")
                old = w.indexes
                w.indexes = [indexes[0], dead_ix]
                stop = None
                try:
                    sw.maker_lock()
                except Refused as e:
                    stop = str(e)
                finally:
                    w.indexes = old
                w.mine_to(lc, sw.taker.s["long"]["refund_height"])
                t_back = sw.refund_long()
                w.mine(lc, 1)
                taker_long = rx(lc, t_back.get("dest"), "taker") if t_back.get("refunded") else 0
                ok = (stop in ("LOCK_QUORUM", "LOCK_UNAVAILABLE", "BTX_TIP_UNAVAILABLE")
                      and not sw.maker.s["short"].get("lock_txid") and taker_long == AMOUNT[lc] - FEE[lc])
                return {"pass": ok, "maker_stopped": stop, "taker_refund": taker_long,
                        "retries": [x for x in INDEX_RETRIES if x["scenario"] and x["scenario"].startswith("I1M")]}

            def s0(d=d, lc=lc, sc=sc):
                """Before paying: a short long leg is refused, a tampered state file is refused, file mode 0600."""
                sw = Swap(w, d, f"s0_{d}", scratch)
                offer = sw.offer()
                terms = sw.accept(offer)
                s = json.loads(sw.taker.path.read_text())
                s["long"]["refund_height"] += 1
                sw.taker.path.write_text(json.dumps(s))
                try:
                    Wallet.load(sw.taker.name, w, sw.taker.path)
                    tampered = None
                except RuntimeError as e:
                    tampered = str(e)
                bad = dict(terms, long=dict(terms["long"], refund_height=sw.tips()[lc] + 1))
                try:
                    sw.handshake(bad)
                    plan = None
                except Refused as e:
                    plan = str(e)
                mode = oct(sw.maker.path.stat().st_mode & 0o777)
                return {"pass": tampered == "STATE_INVALID" and plan == "PLAN_DEADLINES" and mode == "0o600",
                        "tampered_file": tampered, "short_long_leg": plan, "file_mode": mode}

            scenario(f"S0 {d} checks before paying", s0)
            scenario(f"S1 {d} all online", s1)
            scenario(f"S2 {d} maker offline, two watchtowers", s2)
            scenario(f"S2E {d} a watchtower tries to redirect the claim", lambda d=d, lc=lc, sc=sc: s2(d=d, lc=lc, sc=sc, evil=True))
            scenario(f"S2M {d} maker offline, no watchtower (Gegenprobe)", s2m)
            scenario(f"S3 {d} maker never locks (S10: taker locked first)", s3)
            scenario(f"S4 {d} taker never claims, both refund", s4)
            scenario(f"S5 {d} a lying index or service on each side", s5)
            scenario(f"S6 {d} both apps restart between every step", s6)
            scenario(f"S7 {d} maker locks too little", s7)
            scenario(f"S8 {d} taker would claim too late", s8)
            scenario(f"R1 {d} reorg rolls back the taker's claim", r1)
            scenario(f"R2 {d} reorg rolls back the maker's claim", r2)
            scenario(f"R3 {d} reorg rolls back the taker's lock before the maker locks", r3)
            scenario(f"R4 {d} attack on the taker: claim rolled back, maker's refund mined (Gegenprobe)", r4)
            scenario(f"R5 {d} attack on the maker: taker's lock rolled back and spent elsewhere (Gegenprobe)", r5)
            scenario(f"J1 {d} taker skips its claim, refunds, then claims the maker's lock: towers refund the maker", j1)
            scenario(f"J1M {d} the same with claim-only towers: maker loses (Gegenprobe)", lambda d=d: j1(d=d, claim_only=True))
            scenario(f"J2 {d} secret only in the mempool: tower claims at once", j2)
            scenario(f"J3 {d} short timer passes before the taker's claim confirms", j3)
            scenario(f"J4 {d} fee ladder: refused level skipped, next level replaces", j4)
            scenario(f"J5-1 {d} J1 with one tower down", lambda d=d: j1(d=d, down_first=True))
            scenario(f"J5-2 {d} J2 with one tower down", lambda d=d: j2(d=d, down_first=True))
            scenario(f"J5-3 {d} J3 with one tower down", lambda d=d: j3(d=d, down_first=True))
            scenario(f"J5-4 {d} J4 with one tower down", lambda d=d: j4(d=d, down_first=True))
            scenario(f"J6 {d} a tower does not confirm: the maker does not lock", j6)
            scenario(f"J8 {d} always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first", j8)
            scenario(f"J8M {d} the same with a maker that only claims: maker loses (Gegenprobe)", lambda d=d: j8(d=d, refund=False))
            scenario(f"I1 {d} three indexes, two must agree, one down: the swap completes", i1)
            scenario(f"I1M {d} two indexes, one down: the maker does not lock (Gegenprobe)", i1m)
            scenario(f"J7 {d} the maker bumps its lock: refuse, or sign the refund again", j7)
        res["core_calls"] = core.calls
        res["status"] = "PASS" if res["scenarios"] and all(v["passed"] for v in res["scenarios"].values()) else "FAIL"
    except Exception as e:  # noqa: BLE001
        import traceback
        res["error"] = repr(e)[:600]
        res["trace"] = traceback.format_exc()[-2000:]
        log(f"ERROR {e!r}")
    finally:
        for s in servers:
            try:
                s.stop()
            except Exception:  # noqa: BLE001
                pass
        hooks = {}
        if node:
            hooks["btx"] = lambda: node.rpc("stop")
        if crpc:
            hooks["bitcoind"] = lambda: crpc("stop")
        procs.stop_all(hooks)
        if core:
            core.close()
        log.close()
    res["finished"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    res["index_retries"] = INDEX_RETRIES
    (out / "summary.json").write_text(json.dumps(res, indent=1, default=str) + "\n")
    lines = [f"# User-to-user swap demo, regtest, {res['started']}", "", f"Status: **{res['status']}**", "",
             "| Scenario | Pass | Seconds |", "|---|---|---|"]
    for name, v in res["scenarios"].items():
        lines.append(f"| {name} | {'yes' if v['passed'] else 'NO'} | {v['seconds']} |")
    if "error" in res:
        lines += ["", f"Error: `{res['error']}`"]
    (out / "SUMMARY.md").write_text("\n".join(lines) + "\n")
    print("RESULT " + json.dumps({"status": res["status"], "passed": sum(v["passed"] for v in res["scenarios"].values()),
                                  "of": len(res["scenarios"]), "out": str(out)}))
    return 0 if res["status"] == "PASS" else 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", type=Path, required=True)
    ap.add_argument("--pylib", type=Path, required=True, help="directory that holds the btx_swap package")
    ap.add_argument("--btx-tree", type=Path, required=True)
    ap.add_argument("--core-native", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--scratch", type=Path, required=True)
    ap.add_argument("--only", nargs="*")
    a = ap.parse_args()
    for k in ("bin", "pylib", "btx_tree", "core_native", "out", "scratch"):
        setattr(a, k, getattr(a, k).resolve())
    sys.exit(run(a))


if __name__ == "__main__":
    main()
