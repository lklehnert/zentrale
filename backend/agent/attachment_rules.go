package agent

/*
#include "libzentrale_engine.h"
#include <stdbool.h>
#include <stdint.h>
typedef struct { const char *ptr; size_t len; } Text;
typedef enum { Upload, Download, Preview, Invalid, TooLarge, Missing } Transfer;
int64_t zentrale_file_limit(void);
size_t zentrale_max_files(void);
Transfer zentrale_attachment(Text, bool, bool, bool, int64_t);
char *zentrale_filename(Text);
char *zentrale_chat_path(_GoString_);
int64_t zentrale_workspace_limit(_GoString_);
void zentrale_free(char *);
static Text text(_GoString_ s) { return (Text){_GoStringPtr(s), _GoStringLen(s)}; }
static char *filename(_GoString_ s) { return zentrale_filename(text(s)); }
static Transfer transfer(_GoString_ id, bool upload, bool download, bool chat, int64_t size) {
    return zentrale_attachment(text(id), upload, download, chat, size);
}
*/
import "C"

import (
	"errors"
	"fmt"
)

var (
	MaxAttachmentBytes       = int64(C.zentrale_file_limit())
	maxAttachmentsPerMessage = int(C.zentrale_max_files())
	errTooManyAttachments    = fmt.Errorf("at most %d attachments per message", maxAttachmentsPerMessage)
)

type Transfer int

const (
	Upload             Transfer = C.Upload
	Download           Transfer = C.Download
	Preview            Transfer = C.Preview
	InvalidAttachment  Transfer = C.Invalid
	AttachmentTooLarge Transfer = C.TooLarge
)

func AttachmentRequest(id string, upload, download, chat bool, size int64) Transfer {
	return Transfer(C.transfer(id, C.bool(upload), C.bool(download), C.bool(chat), C.int64_t(size)))
}

func WorkspaceFileLimit(preview string) int64 {
	return int64(C.zentrale_workspace_limit(preview))
}

func shortChatDeliveryPath(filename string) (string, error) {
	value := C.zentrale_chat_path(filename)
	if value == nil {
		return "", errShortChatFileNotFound
	}
	defer C.zentrale_free(value)
	return C.GoString(value), nil
}

func attachmentFilename(name string) (string, error) {
	result := C.filename(name)
	if result == nil {
		return "", errors.New("invalid attachment filename")
	}
	defer C.zentrale_free(result)
	return C.GoString(result), nil
}
