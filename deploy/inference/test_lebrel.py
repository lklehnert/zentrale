import unittest
from unittest.mock import MagicMock

from lebrel import complete, MODEL_ID


class TestLebrel(unittest.TestCase):
    def test_require_own_node_and_receipt(self):
        client = MagicMock()
        session = client.return_value.__enter__.return_value
        body = {"messages": [{"role": "user", "content": "test"}],
                "model": "routed/example", "stream": False}
        request = {"kind": "lebrel", "apiKey": "fixture", "body": body}
        with self.assertRaises(ValueError):
            complete(request, client)
        client.assert_not_called()
        body["model"] = MODEL_ID
        self.assertEqual(MODEL_ID, "lebrel/deepseek-v4.1-flash-uncensored")
        session.receipt.return_value.verified = False
        with self.assertRaises(ValueError):
            complete(request, client)
        client.assert_called_once_with(api_key="fixture", attest_node=True,
                                       allow_unverified_chain=False)
        session.receipt.assert_called_once_with(session.create.return_value)
        session.receipt.return_value.verified = True
        self.assertIs(complete(request, client), session.create.return_value)
        session.create.assert_called_with(**body)
