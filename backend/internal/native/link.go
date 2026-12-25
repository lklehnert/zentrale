// Package native links the Rust backend and the host driver against one
// copy of SQLite. Import it from both standalone entry points as well as
// the database package so package tests use the server's SQLite build.
package native

/*
#cgo LDFLAGS: ${SRCDIR}/../../agent/libzentrale_engine.a
#include "../../agent/libzentrale_engine.h"
*/
import "C"

import _ "github.com/mattn/go-sqlite3"
