"""The two names btx_swap.btxindex needs from the reference package's protocol module, unchanged.
(The full module also loads the swap terms schema, which the index quorum does not use.)"""
from __future__ import annotations

from typing import NoReturn


class ProtocolError(ValueError):
    """Stable, non-sensitive error code; never echo an untrusted payload."""


def reject(code: str) -> NoReturn:
    raise ProtocolError(code)
