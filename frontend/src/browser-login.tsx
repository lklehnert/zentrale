export function browserLoginRedirectURI() {
  const base =
    (globalThis as typeof globalThis & { __ZENTRALE_PREVIEW_BASE__?: string })
      .__ZENTRALE_PREVIEW_BASE__ ?? "/";

  return new URL(`${base.replace(/\/$/, "")}/oauth/callback`, location.origin)
    .href;
}
