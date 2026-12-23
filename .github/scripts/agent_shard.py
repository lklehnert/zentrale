"""Select a disjoint slice of `go test -list` for a backend CI worker."""

import re
import sys


def pattern(lines, index, count):
    if not 1 <= index <= count:
        raise ValueError("invalid agent shard")
    names = [name.strip() for name in lines if name.startswith(("Test", "Example", "Fuzz"))]
    selected = names[index - 1::count]
    if not selected or len(names) != len(set(names)):
        raise ValueError("missing or duplicate test inventory")
    return "^(" + "|".join(map(re.escape, selected)) + ")$"


if __name__ == "__main__":
    print(pattern(sys.stdin, int(sys.argv[1]), int(sys.argv[2])))
