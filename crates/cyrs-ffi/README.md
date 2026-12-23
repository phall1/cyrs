# cyrs-ffi

The C interface, for every language that can call C. There are five functions:
a session answers JSON requests, which are those of
[`cyrs-agent`](https://docs.rs/cyrs-agent).

```c
#include "cypher.h"

CypherSession *session = cypher_session_new();
const char *request = "{\"op\": \"check\", \"text\": \"MATCH (n) RETURN m\"}";
char *response = cypher_request(session, request, strlen(request));
puts(response);
cypher_string_free(response);
cypher_session_free(session);
```

`cargo build -p cyrs-ffi --release` makes a shared and a static library;
[the header](include/cypher.h) is checked in. [Go and Node
examples](https://github.com/phall1/cyrs/tree/main/demo/ffi) are complete
programs.

- Free a response with `cypher_string_free`, never with `free`.
- A mistake in a request, or a bug in this library, comes back as
  `{"op": "error", "message": …}`. A panic never unwinds into C.
- A session may move between threads but serves one at a time.
- Functions keep their signature within a major version, and `proto_version`
  changes when the JSON does.

Part of [cyrs](https://github.com/phall1/cyrs), a front end for Cypher and GQL.

Licensed under Apache-2.0 or MIT, as you prefer.
