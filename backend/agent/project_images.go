package agent

import (
	"bytes"
	"errors"
	"image"
	_ "image/jpeg"
	_ "image/png"
	"io"

	"github.com/lklehnert/zentrale/domain"
)

const (
	maxProjectImageBytes           = 8 << 20
	maxProjectImagePixels          = 20_000_000
	maxProjectImageBytesPerRequest = 16 << 20
	maxProjectImagesPerRequest     = 8
)

func readProjectImage(size int64, stream io.Reader) (domain.AttachmentImage, error) {
	if size < 0 || size > maxProjectImageBytes {
		return domain.AttachmentImage{}, ErrWorkspaceFileTooLarge
	}
	data, err := io.ReadAll(io.LimitReader(stream, size))
	if err != nil || int64(len(data)) != size {
		return domain.AttachmentImage{}, errors.New("project image transfer did not complete")
	}

	mimeType := rasterMIME(data)
	if mimeType != "image/png" && mimeType != "image/jpeg" {
		return domain.AttachmentImage{}, errors.New("view_image requires a PNG or JPEG image")
	}
	config, _, err := image.DecodeConfig(bytes.NewReader(data))
	if err != nil || config.Width <= 0 || config.Height <= 0 {
		return domain.AttachmentImage{}, errors.New("invalid image header")
	}
	if config.Width > maxProjectImagePixels/config.Height {
		return domain.AttachmentImage{}, errors.New("project image exceeds 20 megapixels; resize it before viewing")
	}

	return domain.AttachmentImage{MimeType: mimeType, Data: data}, nil
}
