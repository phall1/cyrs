// Checks a query through the C interface of cyrs. See ../README.md.
package main

/*
#cgo CFLAGS: -I../../../crates/cyrs-ffi/include
#cgo LDFLAGS: -L${SRCDIR}/../../../target/release -lcyrs_ffi -Wl,-rpath,${SRCDIR}/../../../target/release
#include <stdlib.h>
#include "cypher.h"
*/
import "C"

import (
	"encoding/json"
	"fmt"
	"log"
	"unsafe"
)

type response struct {
	Op          string
	Message     string
	Diagnostics []struct{ Code, Message string }
}

func ask(session *C.CypherSession, request map[string]any) (response, error) {
	var answer response
	text, err := json.Marshal(request)
	if err != nil {
		return answer, err
	}
	in := C.CString(string(text))
	defer C.free(unsafe.Pointer(in))
	out := C.cypher_request(session, in, C.size_t(len(text)))
	defer C.cypher_string_free(out)
	err = json.Unmarshal([]byte(C.GoString(out)), &answer)
	if err == nil && answer.Op == "error" {
		err = fmt.Errorf("cyrs: %s", answer.Message)
	}
	return answer, err
}

func main() {
	session := C.cypher_session_new()
	defer C.cypher_session_free(session)

	answer, err := ask(session, map[string]any{"op": "check", "text": "MATCH (n) RETURN m"})
	if err != nil {
		log.Fatal(err)
	}
	if len(answer.Diagnostics) != 1 {
		log.Fatalf("expected one diagnostic, got %d", len(answer.Diagnostics))
	}
	for _, d := range answer.Diagnostics {
		fmt.Println(d.Code, d.Message)
	}
}
