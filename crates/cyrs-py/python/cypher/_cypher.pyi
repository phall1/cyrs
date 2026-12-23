from typing import Final

PROTO_VERSION: Final[int]

class Session:
    def respond(self, request: str) -> str: ...
