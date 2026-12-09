import json
import sys

from huggingface_hub import HfApi

request = json.load(sys.stdin)
hub = HfApi(endpoint="https://huggingface.co", token=request["token"])
dataset = request["dataset"]
if request["create_private"]:
    # Refuse an existing repo: an existing public dataset must never be treated
    # as a newly created private one.
    hub.create_repo(dataset, repo_type="dataset", private=True, exist_ok=False)

commit = hub.upload_file(
    path_or_fileobj=sys.argv[1],
    path_in_repo=request["file"],
    repo_id=dataset,
    repo_type="dataset",
    revision=request["revision"],
    commit_message=request["message"],
)
print(commit.oid)
