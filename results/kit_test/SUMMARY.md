# User-to-user swap demo, regtest, 2026-12-15T01:54:59Z

Status: **PASS**

| Scenario | Pass | Seconds |
|---|---|---|
| S0 btc_to_btx checks before paying | yes | 2.9 |
| S1 btc_to_btx all online | yes | 6.8 |
| S2 btc_to_btx maker offline, two watchtowers | yes | 7.3 |
| S2E btc_to_btx a watchtower tries to redirect the claim | yes | 7.9 |
| S2M btc_to_btx maker offline, no watchtower (Gegenprobe) | yes | 10.2 |
| S3 btc_to_btx maker never locks (S10: taker locked first) | yes | 6.0 |
| S4 btc_to_btx taker never claims, both refund | yes | 13.0 |
| S5 btc_to_btx a lying index or service on each side | yes | 9.8 |
| S6 btc_to_btx both apps restart between every step | yes | 7.8 |
| S7 btc_to_btx maker locks too little | yes | 17.1 |
| S8 btc_to_btx taker would claim too late | yes | 20.6 |
| R1 btc_to_btx reorg rolls back the taker's claim | yes | 9.0 |
| R2 btc_to_btx reorg rolls back the maker's claim | yes | 8.2 |
| R3 btc_to_btx reorg rolls back the taker's lock before the maker locks | yes | 8.5 |
| R4 btc_to_btx attack on the taker: claim rolled back, maker's refund mined (Gegenprobe) | yes | 19.1 |
| R5 btc_to_btx attack on the maker: taker's lock rolled back and spent elsewhere (Gegenprobe) | yes | 9.2 |
| J1 btc_to_btx taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | yes | 21.3 |
| J1M btc_to_btx the same with claim-only towers: maker loses (Gegenprobe) | yes | 25.8 |
| J2 btc_to_btx secret only in the mempool: tower claims at once | yes | 7.7 |
| J3 btc_to_btx short timer passes before the taker's claim confirms | yes | 74.9 |
| J4 btc_to_btx fee ladder: refused level skipped, next level replaces | yes | 8.1 |
| J5-1 btc_to_btx J1 with one tower down | yes | 23.3 |
| J5-2 btc_to_btx J2 with one tower down | yes | 8.0 |
| J5-3 btc_to_btx J3 with one tower down | yes | 88.4 |
| J5-4 btc_to_btx J4 with one tower down | yes | 8.5 |
| J6 btc_to_btx a tower does not confirm: the maker does not lock | yes | 4.1 |
| J8 btc_to_btx always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first | yes | 30.5 |
| J8M btc_to_btx the same with a maker that only claims: maker loses (Gegenprobe) | yes | 37.3 |
| I1 btc_to_btx three indexes, two must agree, one down: the swap completes | yes | 9.2 |
| I1M btc_to_btx two indexes, one down: the maker does not lock (Gegenprobe) | yes | 6.2 |
| J7 btc_to_btx the maker bumps its lock: refuse, or sign the refund again | yes | 32.1 |
| S0 btx_to_btc checks before paying | yes | 3.0 |
| S1 btx_to_btc all online | yes | 8.2 |
| S2 btx_to_btc maker offline, two watchtowers | yes | 9.6 |
| S2E btx_to_btc a watchtower tries to redirect the claim | yes | 9.0 |
| S2M btx_to_btc maker offline, no watchtower (Gegenprobe) | yes | 101.3 |
| S3 btx_to_btc maker never locks (S10: taker locked first) | yes | 117.9 |
| S4 btx_to_btc taker never claims, both refund | yes | 151.8 |
| S5 btx_to_btc a lying index or service on each side | yes | 11.2 |
| S6 btx_to_btc both apps restart between every step | yes | 9.6 |
| S7 btx_to_btc maker locks too little | yes | 129.3 |
| S8 btx_to_btc taker would claim too late | yes | 151.4 |
| R1 btx_to_btc reorg rolls back the taker's claim | yes | 9.3 |
| R2 btx_to_btc reorg rolls back the maker's claim | yes | 12.3 |
| R3 btx_to_btc reorg rolls back the taker's lock before the maker locks | yes | 17.3 |
| R4 btx_to_btc attack on the taker: claim rolled back, maker's refund mined (Gegenprobe) | yes | 10.7 |
| R5 btx_to_btc attack on the maker: taker's lock rolled back and spent elsewhere (Gegenprobe) | yes | 13.7 |
| J1 btx_to_btc taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | yes | 153.2 |
| J1M btx_to_btc the same with claim-only towers: maker loses (Gegenprobe) | yes | 175.5 |
| J2 btx_to_btc secret only in the mempool: tower claims at once | yes | 8.9 |
| J3 btx_to_btc short timer passes before the taker's claim confirms | yes | 34.7 |
| J4 btx_to_btc fee ladder: refused level skipped, next level replaces | yes | 9.5 |
| J5-1 btx_to_btc J1 with one tower down | yes | 173.6 |
| J5-2 btx_to_btc J2 with one tower down | yes | 8.4 |
| J5-3 btx_to_btc J3 with one tower down | yes | 37.0 |
| J5-4 btx_to_btc J4 with one tower down | yes | 10.3 |
| J6 btx_to_btc a tower does not confirm: the maker does not lock | yes | 8.7 |
| J8 btx_to_btc always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first | yes | 205.3 |
| J8M btx_to_btc the same with a maker that only claims: maker loses (Gegenprobe) | yes | 215.4 |
| I1 btx_to_btc three indexes, two must agree, one down: the swap completes | yes | 10.7 |
| I1M btx_to_btc two indexes, one down: the maker does not lock (Gegenprobe) | yes | 226.9 |
| J7 btx_to_btc the maker bumps its lock: refuse, or sign the refund again | yes | 16.3 |
