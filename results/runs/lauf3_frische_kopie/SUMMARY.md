# User-to-user swap demo, regtest, 2026-12-15T00:37:17Z

Status: **PASS**

| Scenario | Pass | Seconds |
|---|---|---|
| S0 btc_to_btx checks before paying | yes | 5.8 |
| S1 btc_to_btx all online | yes | 11.9 |
| S2 btc_to_btx maker offline, two watchtowers | yes | 13.0 |
| S2E btc_to_btx a watchtower tries to redirect the claim | yes | 11.9 |
| S2M btc_to_btx maker offline, no watchtower (Gegenprobe) | yes | 10.9 |
| S3 btc_to_btx maker never locks (S10: taker locked first) | yes | 8.1 |
| S4 btc_to_btx taker never claims, both refund | yes | 14.0 |
| S5 btc_to_btx a lying index or service on each side | yes | 13.4 |
| S6 btc_to_btx both apps restart between every step | yes | 12.7 |
| S7 btc_to_btx maker locks too little | yes | 19.3 |
| S8 btc_to_btx taker would claim too late | yes | 22.9 |
| R1 btc_to_btx reorg rolls back the taker's claim | yes | 13.5 |
| R2 btc_to_btx reorg rolls back the maker's claim | yes | 13.4 |
| R3 btc_to_btx reorg rolls back the taker's lock before the maker locks | yes | 12.4 |
| R4 btc_to_btx attack on the taker: claim rolled back, maker's refund mined (Gegenprobe) | yes | 22.3 |
| R5 btc_to_btx attack on the maker: taker's lock rolled back and spent elsewhere (Gegenprobe) | yes | 14.3 |
| J1 btc_to_btx taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | yes | 23.0 |
| J1M btc_to_btx the same with claim-only towers: maker loses (Gegenprobe) | yes | 31.6 |
| J2 btc_to_btx secret only in the mempool: tower claims at once | yes | 10.8 |
| J3 btc_to_btx short timer passes before the taker's claim confirms | yes | 76.6 |
| J4 btc_to_btx fee ladder: refused level skipped, next level replaces | yes | 7.8 |
| J5-1 btc_to_btx J1 with one tower down | yes | 22.5 |
| J5-2 btc_to_btx J2 with one tower down | yes | 8.1 |
| J5-3 btc_to_btx J3 with one tower down | yes | 79.3 |
| J5-4 btc_to_btx J4 with one tower down | yes | 7.5 |
| J6 btc_to_btx a tower does not confirm: the maker does not lock | yes | 4.7 |
| J8 btc_to_btx always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first | yes | 27.8 |
| J8M btc_to_btx the same with a maker that only claims: maker loses (Gegenprobe) | yes | 34.0 |
| I1 btc_to_btx three indexes, two must agree, one down: the swap completes | yes | 8.2 |
| I1M btc_to_btx two indexes, one down: the maker does not lock (Gegenprobe) | yes | 5.9 |
| J7 btc_to_btx the maker bumps its lock: refuse, or sign the refund again | yes | 31.2 |
| S0 btx_to_btc checks before paying | yes | 2.3 |
| S1 btx_to_btc all online | yes | 9.3 |
| S2 btx_to_btc maker offline, two watchtowers | yes | 8.8 |
| S2E btx_to_btc a watchtower tries to redirect the claim | yes | 8.6 |
| S2M btx_to_btc maker offline, no watchtower (Gegenprobe) | yes | 100.6 |
| S3 btx_to_btc maker never locks (S10: taker locked first) | yes | 118.5 |
| S4 btx_to_btc taker never claims, both refund | yes | 164.1 |
| S5 btx_to_btc a lying index or service on each side | yes | 9.4 |
| S6 btx_to_btc both apps restart between every step | yes | 6.4 |
| S7 btx_to_btc maker locks too little | yes | 153.8 |
| S8 btx_to_btc taker would claim too late | yes | 150.2 |
| R1 btx_to_btc reorg rolls back the taker's claim | yes | 6.3 |
| R2 btx_to_btc reorg rolls back the maker's claim | yes | 8.3 |
| R3 btx_to_btc reorg rolls back the taker's lock before the maker locks | yes | 10.2 |
| R4 btx_to_btc attack on the taker: claim rolled back, maker's refund mined (Gegenprobe) | yes | 7.8 |
| R5 btx_to_btc attack on the maker: taker's lock rolled back and spent elsewhere (Gegenprobe) | yes | 11.5 |
| J1 btx_to_btc taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | yes | 177.3 |
| J1M btx_to_btc the same with claim-only towers: maker loses (Gegenprobe) | yes | 162.2 |
| J2 btx_to_btc secret only in the mempool: tower claims at once | yes | 7.6 |
| J3 btx_to_btc short timer passes before the taker's claim confirms | yes | 24.7 |
| J4 btx_to_btc fee ladder: refused level skipped, next level replaces | yes | 7.9 |
| J5-1 btx_to_btc J1 with one tower down | yes | 186.5 |
| J5-2 btx_to_btc J2 with one tower down | yes | 8.2 |
| J5-3 btx_to_btc J3 with one tower down | yes | 26.5 |
| J5-4 btx_to_btc J4 with one tower down | yes | 8.0 |
| J6 btx_to_btc a tower does not confirm: the maker does not lock | yes | 6.1 |
| J8 btx_to_btc always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first | yes | 200.5 |
| J8M btx_to_btc the same with a maker that only claims: maker loses (Gegenprobe) | yes | 211.5 |
| I1 btx_to_btc three indexes, two must agree, one down: the swap completes | yes | 8.1 |
| I1M btx_to_btc two indexes, one down: the maker does not lock (Gegenprobe) | yes | 235.9 |
| J7 btx_to_btc the maker bumps its lock: refuse, or sign the refund again | yes | 17.3 |
