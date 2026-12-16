# CLAUDE.md

Guidance for Claude Code in this repository.

## Commands

```bash
cargo build --release --target wasm32-unknown-unknown            # the plugin
cargo test --test instagram_test --test lookup_test               # tests (lookup_test needs the release build first)
cargo test --test lookup_test -- --ignored                        # live calls to Instagram (the logged-in one needs INSTAGRAM_SESSION_FILE)
```

On Windows, the lib's own test binary can't link (Extism's host functions only exist in the wasm runtime), so tests live in `tests/` and `cargo test` must name them: `instagram_test.rs` includes `src/instagram.rs` with `#[path]`, and `lookup_test.rs` runs the built wasm through Extism. Extism's host crate may need a newer toolchain than the default stable (`cargo +<version> test`).

## Architecture

An Extism WebAssembly plugin for Redseat (`rs-plugin-common-interfaces`).

- `src/lib.rs`: plugin entry points and HTTP (pages asked like a browser navigating, the posts query like Instagram's website). It imports the server's `rs_cache_*` host functions; `lookup_test.rs` gives in-memory ones.
  - `infos()`: `instagram`, capabilities `Lookup` and `Request`, optional `Token` credential (the Instagram session cookie). The version is the crate's minor (0.N.0 is version N).
  - `lookup()`: answers only `RsLookupQuery::Person` whose `socials` hold an Instagram profile link; anything else is `NotApplicable`. Returns `{ result, nextPageKey }` (the server's paginated lookup envelope).
  - `process()`: resolves an Instagram post link (`/p/`, `/reel/`, `/tv/`) from its post page; any other link is 404, so other request plugins get it.
- `src/instagram.rs`: no Extism calls, so it is testable natively.
  - Pages embed their data as JSON in `<script type="application/json">` blocks; the parsers search them by key.
  - Profile page (`/{username}/`), logged out: `xig_user_by_username` gives 12 posts (`polaris_ordered_timeline_connection`), each with `code`, `media_type` (1 photo, 2 video, 8 carousel), `display_uri` (640px), caption and `accessibility_caption` ("… on December 07, 2026", the only date there). `listed_requests()` makes one `Unprocessed` request per post, its url and `origin_url` the post link.
  - Post page (`/p/{code}/`): the post with `taken_at`, `image_versions2.candidates` (the original first), `video_versions` and `carousel_media`. `resolve()` turns the listed request into the file (`FinalPublic`), or for a carousel without `selected_file` returns `NeedFileSelection` with `files` named `{user}_{code}_{n}.ext`.
  - Logged out there is no next page: Instagram's API and GraphQL answer 429 / "Rate limit exceeded" without a session.
  - With the cookie, everything is read logged in (`lookup`, the server's daily checks of a person followed, `process`). Logged in, the profile page embeds no posts but gives the form tokens (`page_tokens()`: `csrf_token`, `LSD`, `DTSGInitialData`). Every page then comes from `POST /graphql/query`, `PolarisProfilePostsTabContentQuery_connection` (`posts_query_body()`, answer `xdt_api__v1__feed__user_timeline_graphql_connection`, same nodes as the profile page, read by `parse_posts_answer()` into the same one-item-per-post list). The page key is the query's `end_cursor`.
  - The query's `doc_id` and the `relayprovider` flags its variables need change with Instagram's releases and are only in its scripts: `PostsQuery::read_script()` reads the profile page's scripts in order until it has both (the way gallery-dl does), kept a day in the server cache (`posts-query`), dropped when the query fails.
  - Instagram retired the REST feed (`/api/v1/feed/user/{pk}/`, 404) in 2026.

The server reads a request's date and caption before a plugin resolves it, so the listed request must carry them (day precision from the accessibility text). Instagram changes these pages from time to time: keep the parsing tolerant (every field optional) and the fixtures in `tests/instagram_test.rs` shaped like real pages.
