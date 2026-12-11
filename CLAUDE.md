# CLAUDE.md

Guidance for Claude Code in this repository.

## Commands

```bash
cargo build --release --target wasm32-unknown-unknown            # the plugin
cargo test --test instagram_test --test lookup_test               # tests (lookup_test needs the release build first)
cargo test --test lookup_test -- --ignored                        # live calls to Instagram, logged out
```

On Windows, the lib's own test binary can't link (Extism's host functions only exist in the wasm runtime), so tests live in `tests/` and `cargo test` must name them: `instagram_test.rs` includes `src/instagram.rs` with `#[path]`, and `lookup_test.rs` runs the built wasm through Extism. Extism's host crate may need a newer toolchain than the default stable (`cargo +<version> test`).

## Architecture

An Extism WebAssembly plugin for Redseat (`rs-plugin-common-interfaces`).

- `src/lib.rs`: plugin entry points and HTTP (pages asked like a browser navigating, the feed API like Instagram's website).
  - `infos()`: `instagram`, capabilities `Lookup` and `Request`, optional `Token` credential (the Instagram session cookie). The version is the crate's minor (0.N.0 is version N).
  - `lookup()`: answers only `RsLookupQuery::Person` whose `socials` hold an Instagram profile link; anything else is `NotApplicable`. Returns `{ result, nextPageKey }` (the server's paginated lookup envelope).
  - `process()`: resolves an Instagram post link (`/p/`, `/reel/`, `/tv/`) from its post page; any other link is 404, so other request plugins get it.
- `src/instagram.rs`: no Extism calls, so it is testable natively.
  - Pages embed their data as JSON in `<script type="application/json">` blocks; the parsers search them by key.
  - Profile page (`/{username}/`): `xig_user_by_username` gives the user's pk and 12 posts (`polaris_ordered_timeline_connection`), each with `code`, `media_type` (1 photo, 2 video, 8 carousel), `display_uri` (640px), caption and `accessibility_caption` ("… on December 07, 2026", the only date there). `listed_requests()` makes one `Unprocessed` request per post, its url and `origin_url` the post link.
  - Post page (`/p/{code}/`): the post with `taken_at`, `image_versions2.candidates` (the original first), `video_versions` and `carousel_media`. `resolve()` turns the listed request into the file (`FinalPublic`), or for a carousel without `selected_file` returns `NeedFileSelection` with `files` named `{user}_{code}_{n}.ext`.
  - The profile and post pages are always read logged out: the server checks a person followed once a day on its own (`lookup`, then `process` for each new post), which must not run on the user's account. The cookie serves only the feed API.
  - With the cookie, later pages come from `/api/v1/feed/user/{pk}/?count=12&max_id=` (full size already, `post_requests()`). The page key is `{user_pk}:{max_id}`, the first one built from the last listed post (`{post pk}_{user pk}`).

The server reads a request's date and caption before a plugin resolves it, so the listed request must carry them (day precision from the accessibility text). Instagram changes these pages from time to time: keep the parsing tolerant (every field optional) and the fixtures in `tests/instagram_test.rs` shaped like real pages.
