package agent

import "unicode/utf8"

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
