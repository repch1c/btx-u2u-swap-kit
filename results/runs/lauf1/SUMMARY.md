# User-to-user swap demo, regtest, 2026-12-14T22:39:23Z

Status: **PASS**

| Scenario | Pass | Seconds |
|---|---|---|
| S0 btc_to_btx checks before paying | yes | 11.9 |
| S1 btc_to_btx all online | yes | 23.4 |
| S2 btc_to_btx maker offline, two watchtowers | yes | 23.3 |
| S2E btc_to_btx a watchtower tries to redirect the claim | yes | 22.2 |
| S2M btc_to_btx maker offline, no watchtower (Gegenprobe) | yes | 30.3 |
| S3 btc_to_btx maker never locks (S10: taker locked first) | yes | 17.3 |
| S4 btc_to_btx taker never claims, both refund | yes | 23.1 |
| S5 btc_to_btx a lying index or service on each side | yes | 26.1 |
| S6 btc_to_btx both apps restart between every step | yes | 26.8 |
| S7 btc_to_btx maker locks too little | yes | 30.3 |
| S8 btc_to_btx taker would claim too late | yes | 36.5 |
| R1 btc_to_btx reorg rolls back the taker's claim | yes | 25.5 |
| R2 btc_to_btx reorg rolls back the maker's claim | yes | 23.3 |
| R3 btc_to_btx reorg rolls back the taker's lock before the maker locks | yes | 26.6 |
| R4 btc_to_btx attack on the taker: claim rolled back, maker's refund mined (Gegenprobe) | yes | 41.5 |
| R5 btc_to_btx attack on the maker: taker's lock rolled back and spent elsewhere (Gegenprobe) | yes | 24.6 |
| J1 btc_to_btx taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | yes | 31.4 |
| J1M btc_to_btx the same with claim-only towers: maker loses (Gegenprobe) | yes | 56.7 |
| J2 btc_to_btx secret only in the mempool: tower claims at once | yes | 25.6 |
| J3 btc_to_btx short timer passes before the taker's claim confirms | yes | 126.5 |
| J4 btc_to_btx fee ladder: refused level skipped, next level replaces | yes | 19.5 |
| J5-1 btc_to_btx J1 with one tower down | yes | 42.7 |
| J5-2 btc_to_btx J2 with one tower down | yes | 24.5 |
| J5-3 btc_to_btx J3 with one tower down | yes | 124.6 |
| J5-4 btc_to_btx J4 with one tower down | yes | 16.1 |
| J6 btc_to_btx a tower does not confirm: the maker does not lock | yes | 10.3 |
| J8 btc_to_btx always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first | yes | 35.4 |
| J8M btc_to_btx the same with a maker that only claims: maker loses (Gegenprobe) | yes | 41.9 |
| I1 btc_to_btx three indexes, two must agree, one down: the swap completes | yes | 17.3 |
| I1M btc_to_btx two indexes, one down: the maker does not lock (Gegenprobe) | yes | 13.3 |
| J7 btc_to_btx the maker bumps its lock: refuse, or sign the refund again | yes | 47.5 |
| S0 btx_to_btc checks before paying | yes | 9.7 |
| S1 btx_to_btc all online | yes | 17.9 |
| S2 btx_to_btc maker offline, two watchtowers | yes | 23.5 |
| S2E btx_to_btc a watchtower tries to redirect the claim | yes | 20.6 |
| S2M btx_to_btc maker offline, no watchtower (Gegenprobe) | yes | 141.7 |
| S3 btx_to_btc maker never locks (S10: taker locked first) | yes | 159.7 |
| S4 btx_to_btc taker never claims, both refund | yes | 136.9 |
| S5 btx_to_btc a lying index or service on each side | yes | 31.9 |
| S6 btx_to_btc both apps restart between every step | yes | 24.8 |
| S7 btx_to_btc maker locks too little | yes | 170.5 |
| S8 btx_to_btc taker would claim too late | yes | 149.0 |
| R1 btx_to_btc reorg rolls back the taker's claim | yes | 27.5 |
| R2 btx_to_btc reorg rolls back the maker's claim | yes | 25.7 |
| R3 btx_to_btc reorg rolls back the taker's lock before the maker locks | yes | 35.1 |
| R4 btx_to_btc attack on the taker: claim rolled back, maker's refund mined (Gegenprobe) | yes | 27.0 |
| R5 btx_to_btc attack on the maker: taker's lock rolled back and spent elsewhere (Gegenprobe) | yes | 29.6 |
| J1 btx_to_btc taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | yes | 146.3 |
| J1M btx_to_btc the same with claim-only towers: maker loses (Gegenprobe) | yes | 178.5 |
| J2 btx_to_btc secret only in the mempool: tower claims at once | yes | 21.2 |
| J3 btx_to_btc short timer passes before the taker's claim confirms | yes | 77.5 |
| J4 btx_to_btc fee ladder: refused level skipped, next level replaces | yes | 21.8 |
| J5-1 btx_to_btc J1 with one tower down | yes | 192.9 |
| J5-2 btx_to_btc J2 with one tower down | yes | 23.9 |
| J5-3 btx_to_btc J3 with one tower down | yes | 79.8 |
| J5-4 btx_to_btc J4 with one tower down | yes | 21.7 |
| J6 btx_to_btc a tower does not confirm: the maker does not lock | yes | 21.5 |
| J8 btx_to_btc always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first | yes | 255.4 |
| J8M btx_to_btc the same with a maker that only claims: maker loses (Gegenprobe) | yes | 218.3 |
| I1 btx_to_btc three indexes, two must agree, one down: the swap completes | yes | 23.5 |
| I1M btx_to_btc two indexes, one down: the maker does not lock (Gegenprobe) | yes | 188.5 |
| J7 btx_to_btc the maker bumps its lock: refuse, or sign the refund again | yes | 39.1 |
