package agent

import (
	"errors"
)

func stringsArg(arguments map[string]any, key string) ([]string, error) {
	values, valid := arguments[key].([]any)
	if !valid {
		return nil, errors.New("expected string array")
	}

	result := make([]string, 0, len(values))

	for _, item := range values {
		value, valid := item.(string)
		if !valid || !noSecrets(value) {
			return nil, errors.New("expected string array")
		}

		result = append(result, value)
	}

	return result, nil
}
