/* The C interface of cyrs, a front end for Cypher and GQL.
 *
 * Written by `cargo xtask cbindgen`: do not edit. An example is in
 * crates/cyrs-ffi/README.md.
 */

#ifndef CYPHER_H
#define CYPHER_H

#include <stdint.h>
#include <stddef.h>

/*
 A conversation. It keeps its schema until that is changed.
 */
typedef struct CypherSession CypherSession;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

/*
 The version of the protocol, which every response repeats.
 */
uint32_t cypher_proto_version(void);

/*
 Starts a session. Free it with `cypher_session_free`.
 */
struct CypherSession *cypher_session_new(void);

/*
 Ends a session. NULL is allowed.

 # Safety
 `session` is NULL or from `cypher_session_new`, and not used again.
 */
void cypher_session_free(struct CypherSession *session);

/*
 Answers a request of `length` bytes of JSON; it needs no NUL at the end.
 The response is never NULL. Free it with `cypher_string_free`.

 # Safety
 `session` is NULL or from `cypher_session_new`, and no other thread uses it
 now. `request` is NULL or points to `length` readable bytes.
 */
char *cypher_request(struct CypherSession *session,
                     const char *request,
                     size_t length);

/*
 Frees a response. NULL is allowed.

 # Safety
 `string` is NULL or from `cypher_request`, and not used again.
 */
void cypher_string_free(char *string);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* CYPHER_H */
