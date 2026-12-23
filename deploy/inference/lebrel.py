"""Single request pipe. Never route a prompt beyond the attested edition."""
import json
import sys

from lebrel_encrypted import Lebrel, MODEL_ID
from lebrel_encrypted.client import APIError


def complete(request, client=Lebrel):
    body = request["body"]
    if (request["kind"] != "lebrel" or body["model"] != MODEL_ID
            or body["stream"] is not False):
        raise ValueError("Unsupported encrypted request")
    with client(api_key=request["apiKey"], attest_node=True,
                allow_unverified_chain=False) as session:
        result = session.create(**body)
        if not session.receipt(result).verified:
            raise ValueError("Unverified receipt")
        return result


if __name__ == "__main__":
    try:
        reply = {"status": 200, "result": complete(json.load(sys.stdin))}
    except APIError as error:
        reply = {"status": error.status_code}
    except Exception:
        reply = {"status": 0}
    json.dump(reply, sys.stdout, allow_nan=False)
