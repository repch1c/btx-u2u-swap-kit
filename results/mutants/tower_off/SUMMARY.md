# User-to-user swap demo, regtest, 2026-12-15T01:23:26Z

Status: **FAIL**

| Scenario | Pass | Seconds |
|---|---|---|
| S2 btc_to_btx maker offline, two watchtowers | NO | 4.3 |
| S2E btc_to_btx a watchtower tries to redirect the claim | NO | 4.3 |
| S2M btc_to_btx maker offline, no watchtower (Gegenprobe) | yes | 6.6 |
| J1 btc_to_btx taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | NO | 10.6 |
| J1M btc_to_btx the same with claim-only towers: maker loses (Gegenprobe) | yes | 10.4 |
| J2 btc_to_btx secret only in the mempool: tower claims at once | NO | 4.2 |
| J3 btc_to_btx short timer passes before the taker's claim confirms | NO | 28.7 |
| J4 btc_to_btx fee ladder: refused level skipped, next level replaces | NO | 4.9 |
| J5-1 btc_to_btx J1 with one tower down | NO | 17.1 |
| J5-2 btc_to_btx J2 with one tower down | NO | 4.6 |
| J5-3 btc_to_btx J3 with one tower down | NO | 43.4 |
| J5-4 btc_to_btx J4 with one tower down | NO | 5.0 |
| J6 btc_to_btx a tower does not confirm: the maker does not lock | yes | 2.8 |
| J8 btc_to_btx always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first | yes | 20.2 |
| J8M btc_to_btx the same with a maker that only claims: maker loses (Gegenprobe) | yes | 21.7 |
| I1 btc_to_btx three indexes, two must agree, one down: the swap completes | yes | 5.3 |
| I1M btc_to_btx two indexes, one down: the maker does not lock (Gegenprobe) | yes | 4.6 |
| J7 btc_to_btx the maker bumps its lock: refuse, or sign the refund again | NO | 18.6 |
| S2 btx_to_btc maker offline, two watchtowers | NO | 5.5 |
| S2E btx_to_btc a watchtower tries to redirect the claim | NO | 5.4 |
| S2M btx_to_btc maker offline, no watchtower (Gegenprobe) | yes | 78.9 |
| J1 btx_to_btc taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | NO | 96.2 |
| J1M btx_to_btc the same with claim-only towers: maker loses (Gegenprobe) | yes | 106.5 |
| J2 btx_to_btc secret only in the mempool: tower claims at once | NO | 8.7 |
| J3 btx_to_btc short timer passes before the taker's claim confirms | NO | 26.1 |
| J4 btx_to_btc fee ladder: refused level skipped, next level replaces | NO | 8.9 |
| J5-1 btx_to_btc J1 with one tower down | NO | 99.6 |
| J5-2 btx_to_btc J2 with one tower down | NO | 8.2 |
| J5-3 btx_to_btc J3 with one tower down | NO | 30.6 |
| J5-4 btx_to_btc J4 with one tower down | NO | 9.6 |
| J6 btx_to_btc a tower does not confirm: the maker does not lock | yes | 7.8 |
| J8 btx_to_btc always-on maker, no towers: taker skips its claim, refunds, claims late: maker refunded first | yes | 119.4 |
| J8M btx_to_btc the same with a maker that only claims: maker loses (Gegenprobe) | yes | 134.5 |
| I1 btx_to_btc three indexes, two must agree, one down: the swap completes | yes | 7.9 |
| I1M btx_to_btc two indexes, one down: the maker does not lock (Gegenprobe) | yes | 134.6 |
| J7 btx_to_btc the maker bumps its lock: refuse, or sign the refund again | NO | 9.6 |
