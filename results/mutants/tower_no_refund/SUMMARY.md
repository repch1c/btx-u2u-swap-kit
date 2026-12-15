# User-to-user swap demo, regtest, 2026-12-15T01:46:35Z

Status: **FAIL**

| Scenario | Pass | Seconds |
|---|---|---|
| J1 btc_to_btx taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | NO | 18.0 |
| J1M btc_to_btx the same with claim-only towers: maker loses (Gegenprobe) | yes | 17.6 |
| J5-1 btc_to_btx J1 with one tower down | NO | 14.7 |
| J1 btx_to_btc taker skips its claim, refunds, then claims the maker's lock: towers refund the maker | NO | 28.9 |
| J1M btx_to_btc the same with claim-only towers: maker loses (Gegenprobe) | yes | 31.5 |
| J5-1 btx_to_btc J1 with one tower down | NO | 27.4 |
