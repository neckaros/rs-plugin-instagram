# rs-plugin-instagram

A [Redseat](https://github.com/neckaros/redseat-rust) plugin that lists the latest photos and videos a person posted on Instagram, so they can be added to the library.

It reads the Instagram username from the person's links: add their profile link (`https://www.instagram.com/<username>/`) to the person. Looking for media of that person then shows their latest posts, and the ones you add are tagged with the person and dated with the post.

## How it works

- **Looking** reads only the person's profile page: one item per post, with its 640px picture as thumbnail, its caption and its day. The item's address is the post's link.
- **Adding** a post opens its page and downloads the photo or video full size. A carousel (several photos or videos in one post) asks which file to add; its files are named `<username>_<post>_<n>.jpg|mp4`.

Each post's link is the media's origin, so adding the same file twice is caught as a duplicate.

## Credential (optional)

The plugin reads profiles and posts logged out: the latest 12 posts, and each post when it is added. Private accounts can't be read.

To page back past the latest 12 posts, set an Instagram session cookie as the plugin's token credential: the `sessionid` cookie of a logged-in instagram.com browser session (or the whole cookie string). It is only used for those further pages, through the feed Instagram's website uses, never for the profile or post pages, so the server's daily checks of a person followed stay logged out. Instagram may flag an account used this way, so a secondary account is safer.

## Notes

- Instagram has no public API for this: the plugin reads the data Instagram's web pages embed, which Instagram can change at any time. Logged out, Instagram's API answers HTTP 429, so it isn't used.
- Thumbnail addresses are signed and expire after a few days; adding a post always fetches fresh ones.

## Build

```bash
cargo build --release --target wasm32-unknown-unknown
```

Pushing a new version in `Cargo.toml` to `main` publishes a release with `rs_plugin_instagram.wasm`.
