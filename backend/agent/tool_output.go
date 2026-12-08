package agent

import (
	"fmt"
	"math"
	"unicode/utf8"
)

func outputPreview(content string, budget int) (string, int) {
	if len(content) <= budget {
		return content, len(content)
	}

	head := budget / 2

	for head > 0 && !utf8.RuneStart(content[head]) {
		head--
	}

	tail := len(content) - (budget - head)

	for tail < len(content) && !utf8.RuneStart(content[tail]) {
		tail++
	}

	return content[:head] + "\n[... output omitted ...]\n" + content[tail:], head
}

func outputInteger(arguments map[string]any, name string, fallback, minimum, maximum int) (int, error) {
	value, exists := arguments[name]
	if !exists {
		return fallback, nil
	}

	if integer, ok := value.(int); ok {
		value = float64(integer)
	}

	number, ok := value.(float64)
	if !ok ||
		math.IsNaN(number) ||
		math.IsInf(number, 0) ||
		number < float64(minimum) ||
		number > float64(maximum) ||
		math.Trunc(number) != number {
		return 0, fmt.Errorf("%s must be an integer between %d and %d", name, minimum, maximum)
	}

	return int(number), nil
}
