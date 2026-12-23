import re
import unittest

from agent_shard import pattern


class AgentShardTests(unittest.TestCase):
    def test_partition(self):
        tests = ["TestA", "TestAB", "ExampleXY", "FuzzFiles", "TestZ"]
        inventory = tests + ["ok github.com/lklehnert/zentrale/agent"]
        matches = [re.compile(pattern(inventory, shard, 3)) for shard in range(1, 4)]
        for name in tests:
            self.assertEqual(sum(bool(m.match(name)) for m in matches), 1)
        with self.assertRaises(ValueError):
            pattern([], 1, 3)
