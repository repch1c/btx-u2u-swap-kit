# User-to-user swap demo, regtest, 2026-12-14T23:43:41Z

Status: **PASS**

| Scenario | Pass | Seconds |
|---|---|---|
| S0 btc_to_btx checks before paying | yes | 12.5 |
| S1 btc_to_btx all online | yes | 18.3 |
| S2 btc_to_btx maker offline, two watchtowers | yes | 17.1 |
| S2E btc_to_btx a watchtower tries to redirect the claim | yes | 20.3 |
| S2M btc_to_btx maker offline, no watchtower (Gegenprobe) | yes | 18.3 |
| S3 btc_to_btx maker never locks (S10: taker locked first) | yes | 11.8 |
| S4 btc_to_btx taker never claims, both refund | yes | 24.3 |
| S5 btc_to_btx a lying index or service on each side | yes | 26.3 |
| S6 btc_to_btx both apps restart between every step | yes | 22.0 |
| S7 btc_to_btx maker locks too little | yes | 24.7 |
| S8 btc_to_btx taker would claim too late | yes | 32.9 |
| R1 btc_to_btx reorg rolls back the taker's claim | yes | 19.0 |
| R2 btc_to_btx reorg rolls back the maker's claim | yes | 21.9 |
| R3 btc_to_btx reorg rolls back the taker's lock before the maker locks | yes | 18.4 |
| R4 btc_to_btx attack on the taker: claim rolled back, maker's refund mined (Gegenprobe) | yes | 29.7 |
| R5 btc_to_btx attack on the maker: taker's lock rolled back and spent elsewhere (Gegenprobe) | yes | 19.9 |
| J1 btc_to_btx taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | yes | 31.2 |
| J1M btc_to_btx the same with claim-only towers: maker loses (Gegenprobe) | yes | 38.8 |
| J2 btc_to_btx secret only in the mempool: tower claims at once | yes | 17.9 |
| J3 btc_to_btx short timer passes before the taker's claim confirms | yes | 114.2 |
| J4 btc_to_btx fee ladder: refused level skipped, next level replaces | yes | 25.7 |
| J5-1 btc_to_btx J1 with one tower down | yes | 46.5 |
| J5-2 btc_to_btx J2 with one tower down | yes | 23.1 |
| J5-3 btc_to_btx J3 with one tower down | yes | 109.2 |
| J5-4 btc_to_btx J4 with one tower down | yes | 13.9 |
| J6 btc_to_btx a tower does not confirm: the maker does not lock | yes | 12.7 |
| J8 btc_to_btx always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first | yes | 38.8 |
| J8M btc_to_btx the same with a maker that only claims: maker loses (Gegenprobe) | yes | 51.5 |
| I1 btc_to_btx three indexes, two must agree, one down: the swap completes | yes | 18.7 |
| I1M btc_to_btx two indexes, one down: the maker does not lock (Gegenprobe) | yes | 10.3 |
| J7 btc_to_btx the maker bumps its lock: refuse, or sign the refund again | yes | 49.5 |
| S0 btx_to_btc checks before paying | yes | 9.5 |
| S1 btx_to_btc all online | yes | 17.5 |
| S2 btx_to_btc maker offline, two watchtowers | yes | 16.0 |
| S2E btx_to_btc a watchtower tries to redirect the claim | yes | 20.2 |
| S2M btx_to_btc maker offline, no watchtower (Gegenprobe) | yes | 112.1 |
| S3 btx_to_btc maker never locks (S10: taker locked first) | yes | 137.5 |
| S4 btx_to_btc taker never claims, both refund | yes | 128.1 |
| S5 btx_to_btc a lying index or service on each side | yes | 18.9 |
| S6 btx_to_btc both apps restart between every step | yes | 18.4 |
| S7 btx_to_btc maker locks too little | yes | 123.6 |
| S8 btx_to_btc taker would claim too late | yes | 134.3 |
| R1 btx_to_btc reorg rolls back the taker's claim | yes | 16.2 |
| R2 btx_to_btc reorg rolls back the maker's claim | yes | 17.7 |
| R3 btx_to_btc reorg rolls back the taker's lock before the maker locks | yes | 21.6 |
| R4 btx_to_btc attack on the taker: claim rolled back, maker's refund mined (Gegenprobe) | yes | 17.3 |
| R5 btx_to_btc attack on the maker: taker's lock rolled back and spent elsewhere (Gegenprobe) | yes | 21.4 |
| J1 btx_to_btc taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | yes | 137.5 |
| J1M btx_to_btc the same with claim-only towers: maker loses (Gegenprobe) | yes | 159.1 |
| J2 btx_to_btc secret only in the mempool: tower claims at once | yes | 21.0 |
| J3 btx_to_btc short timer passes before the taker's claim confirms | yes | 67.1 |
| J4 btx_to_btc fee ladder: refused level skipped, next level replaces | yes | 20.7 |
| J5-1 btx_to_btc J1 with one tower down | yes | 149.6 |
| J5-2 btx_to_btc J2 with one tower down | yes | 15.8 |
| J5-3 btx_to_btc J3 with one tower down | yes | 65.2 |
| J5-4 btx_to_btc J4 with one tower down | yes | 17.4 |
| J6 btx_to_btc a tower does not confirm: the maker does not lock | yes | 16.4 |
| J8 btx_to_btc always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first | yes | 175.7 |
| J8M btx_to_btc the same with a maker that only claims: maker loses (Gegenprobe) | yes | 191.3 |
| I1 btx_to_btc three indexes, two must agree, one down: the swap completes | yes | 15.0 |
| I1M btx_to_btc two indexes, one down: the maker does not lock (Gegenprobe) | yes | 185.7 |
| J7 btx_to_btc the maker bumps its lock: refuse, or sign the refund again | yes | 24.7 |
