# Smaug Humanizer

Zentrale sends one request per approved batch to the configured HTTPS endpoint.
The endpoint receives the model ID and passages, then returns one rewrite per
passage in input order.

```json
{ "model": "abacusai/Smaug-Humanizer", "texts": ["First passage", "Second passage"] }
```

```json
{ "texts": ["First rewrite", "Second rewrite"] }
```

In **Model providers → Smaug endpoint**, enter the service URL and choose
Bearer, Modal proxy token or no authentication as appropriate.

## Modal deployment

From this directory, deploy using an existing Modal account and CLI configuration.

```sh
ZENTRALE_HUMANIZER_MODEL=abacusai/Smaug-Humanizer modal deploy modal_app.py
```

Use the published `rewrite` web URL and its proxy token ID and secret.
The GPU function uses a single-use container and has a 135-second runtime
limit. The web function cancels unfinished work when the client disconnects.
Zentrale allows up to four minutes including startup.
[Model card](https://huggingface.co/abacusai/Smaug-Humanizer) · [Modal proxy tokens](https://modal.com/docs/guide/webhook-proxy-auth)
