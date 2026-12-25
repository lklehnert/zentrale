package datastore

/*
#include "../agent/libzentrale_engine.h"
typedef struct ZentraleImport ZentraleImport;
char *zentrale_import_begin(_GoString_ source, _GoString_ target,_GoString_ nonce,int sqlite, ZentraleImport **stage);
char *zentrale_import_data(ZentraleImport *, char **counts);
void zentrale_import_cancel(ZentraleImport *);
char *zentrale_import_sessions(ZentraleImport *);
char *zentrale_import_publish(ZentraleImport *);
void zentrale_import_free(ZentraleImport *);
void zentrale_free(char *);
*/
import "C"

import (
	"context"
	"crypto/rand"
	"encoding/json"
	"fmt"
)

type importStage struct {
	handle *C.ZentraleImport
}

func beginImport(source, destination string, duck bool) (importStage, []byte, error) {
	var stage importStage
	var sqlite C.int = 1
	if duck {
		sqlite = 0
	}
	raw := C.zentrale_import_begin(source, destination, rand.Text(), sqlite, &stage.handle)
	if stage.handle == nil {
		return stage, nil, nativeError(raw)
	}
	defer C.zentrale_free(raw)
	if !duck {
		return stage, nil, nil
	}
	return stage, []byte(C.GoString(raw)), nil
}

func (s importStage) close() { C.zentrale_import_free(s.handle) }

func ImportSQLite(ctx context.Context, source, destination string) (map[string]int64, error) {
	return importDatabase(ctx, source, destination, nil)
}

// Only the optional DuckDB importer supplies an external reader.
func importDatabase(ctx context.Context, source, destination string, read func(context.Context, []byte) (map[string]int64, error)) (map[string]int64, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	stage, plan, err := beginImport(source, destination, read != nil)
	if err != nil {
		return nil, err
	}
	defer stage.close()
	var counts map[string]int64
	if read != nil {
		counts, err = read(ctx, plan)
		if err != nil {
			return nil, err
		}
	}
	copied, err := stage.migrate(ctx)
	if err != nil {
		return nil, err
	}
	if read == nil {
		counts = copied
	}
	if err := stage.publish(ctx); err != nil {
		return nil, err
	}
	return counts, nil
}

// Never release the stage while its cancellation callback is running.
func (s importStage) migrate(ctx context.Context) (map[string]int64, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	done := make(chan struct{})
	stop := context.AfterFunc(ctx, func() {
		C.zentrale_import_cancel(s.handle)
		close(done)
	})
	var raw *C.char
	failure := C.zentrale_import_data(s.handle, &raw)
	if !stop() {
		<-done
	}
	defer C.zentrale_free(raw)
	err := nativeError(failure)
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if err != nil {
		return nil, err
	}
	if raw == nil || *raw == 0 {
		return nil, nil
	}
	var counts map[string]int64
	err = json.Unmarshal([]byte(C.GoString(raw)), &counts)
	return counts, err
}

func (s importStage) publish(ctx context.Context) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	if failure := C.zentrale_import_sessions(s.handle); failure != nil {
		defer C.zentrale_free(failure)
		return fmt.Errorf("copy native conversations: %s", C.GoString(failure))
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	if failure := C.zentrale_import_publish(s.handle); failure != nil {
		defer C.zentrale_free(failure)
		return fmt.Errorf("publish import: %s", C.GoString(failure))
	}
	return nil
}
