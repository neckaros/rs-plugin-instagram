#[allow(dead_code)]
#[path = "../src/instagram.rs"]
mod instagram;

use instagram::{
    cookie_header, day_from_accessibility, feed_url, listed_requests, max_id_after,
    owner_of_post_page, page_key, parse_feed, parse_page_key, parse_post_page,
    parse_profile_page, post_code, post_requests, resolve, username_from_socials, Kind,
};
use rs_plugin_common_interfaces::{RsFileType, RsLink, RsLinkType, RsRequest, RsRequestStatus};

/// Wraps JSON as a page embeds it, after an unrelated block, inside the deep
/// wrappers Instagram's pages use.
fn page(data: &str) -> String {
    format!(
        r#"<html><head><script type="application/json" data-sjs>{{"require":[["Other",null]]}}</script></head>
<body><script type="application/json" data-content-len="1" data-sjs>{{"require":[["ScheduledServerJS","handle",null,[{{"__bbox":{{"require":[["RelayPrefetchedStreamCache","next",[],["key",{{"__bbox":{{"result":{{"data":{}}}}}}}]]]}}}}]]]}}</script></body></html>"#,
        data
    )
}

/// A profile page (trimmed): a photo, a video and a carousel.
fn profile_page() -> String {
    page(
        r#"{"xig_user_by_username":{"pk":"1234","id":"1234","polaris_ordered_timeline_connection":{
  "edges":[
    {"node":{"__typename":"XIGPolarisImageMedia","pk":"111","code":"PHOTO1","media_type":1,
      "accessibility_caption":"Photo by Someone on December 07, 2026. May be an image of a beach.",
      "caption":{"text":"Sunset\nat the beach"},"display_uri":"https://cdn.test/photo1_640.jpg"},"cursor":"a"},
    {"node":{"__typename":"XIGPolarisVideoMedia","pk":"222","code":"VIDEO1","media_type":2,
      "accessibility_caption":null,"caption":null,"display_uri":"https://cdn.test/video1_cover.jpg"},"cursor":"b"},
    {"node":{"__typename":"XIGPolarisCarouselMedia","pk":"333","code":"CAROUSEL1","media_type":8,
      "accessibility_caption":"Photo shared by Someone on March 01, 2024 tagging @friend.",
      "caption":{"text":"Two pictures"},"display_uri":"https://cdn.test/carousel_640.jpg"},"cursor":"c"}
  ],
  "page_info":{"end_cursor":"c","has_next_page":true}}}}"#,
    )
}

/// A carousel's post page (trimmed): a picture and a video.
fn carousel_page() -> String {
    page(
        r#"{"xdt_api__v1__media__shortcode__web_info":{"items":[{
  "code":"CAROUSEL1","pk":"333","media_type":8,"taken_at":1709280000,
  "user":{"username":"someone","pk":"1234"},
  "caption":{"text":"Two pictures"},
  "image_versions2":{"candidates":[{"url":"https://cdn.test/c_cover.jpg"}]},
  "carousel_media":[
    {"media_type":1,"image_versions2":{"candidates":[
      {"url":"https://cdn.test/c1_full.jpg"},{"url":"https://cdn.test/c1_p320x320.jpg"}]}},
    {"media_type":2,"image_versions2":{"candidates":[{"url":"https://cdn.test/c2_cover.jpg"}]},
      "video_versions":[{"type":101,"url":"https://cdn.test/c2.mp4"},{"type":102,"url":"https://cdn.test/c2_small.mp4"}]}
  ]}]}}"#,
    )
}

/// A video's post page (trimmed), with widths on the files.
fn video_page() -> String {
    page(
        r#"{"xdt_api__v1__media__shortcode__web_info":{"items":[{
  "code":"VIDEO1","pk":"222","media_type":2,"taken_at":1700000000,
  "user":{"username":"someone"},"caption":null,
  "image_versions2":{"candidates":[{"url":"https://cdn.test/v_cover.jpg","width":1080}]},
  "video_versions":[{"url":"https://cdn.test/v_480.mp4","width":480},{"url":"https://cdn.test/v_720.mp4","width":720}]
}]}}"#,
    )
}

fn instagram(id: &str, kind: Option<RsLinkType>) -> RsLink {
    RsLink {
        platform: "instagram".into(),
        kind,
        id: id.into(),
        ..Default::default()
    }
}

#[test]
fn finds_the_username_in_the_persons_links() {
    let links = vec![
        RsLink {
            platform: "twitter".into(),
            id: "other".into(),
            ..Default::default()
        },
        instagram("ABC123", Some(RsLinkType::Post)),
        instagram("@some.one_", Some(RsLinkType::Profile)),
    ];
    assert_eq!(username_from_socials(Some(&links)), Some("some.one_".into()));
    assert_eq!(username_from_socials(Some(&links[..2])), None);
    assert_eq!(username_from_socials(None), None);
    assert_eq!(
        username_from_socials(Some(&[instagram("bad name", None)])),
        None
    );
}

#[test]
fn reads_post_codes_from_links_only() {
    assert_eq!(post_code("https://www.instagram.com/p/DgqSvVqn29N/"), Some("DgqSvVqn29N".into()));
    assert_eq!(post_code("https://instagram.com/reel/Ab_c-1/?igsh=x"), Some("Ab_c-1".into()));
    assert_eq!(post_code("https://www.instagram.com/someone/"), None);
    assert_eq!(post_code("https://cdn.test/p/abc/"), None);
    assert_eq!(post_code("https://www.instagram.com/p/"), None);
}

#[test]
fn reads_the_day_of_an_accessibility_text() {
    // 2026-12-07 00:00 UTC
    assert_eq!(
        day_from_accessibility("Photo by NASA on December 07, 2026. May be an image of space."),
        Some(1_796_601_600_000)
    );
    assert_eq!(
        day_from_accessibility("Photo shared by A on B on March 01, 2024 tagging @c."),
        Some(1_709_251_200_000)
    );
    assert_eq!(day_from_accessibility("May be an image of a cat"), None);
}

#[test]
fn lists_posts_from_a_profile_page() {
    let profile = parse_profile_page(&profile_page()).expect("a profile");
    assert_eq!(profile.user_pk.as_deref(), Some("1234"));
    let kinds: Vec<Kind> = profile.posts.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, [Kind::Photo, Kind::Video, Kind::Carousel]);
    assert_eq!(profile.posts[0].created, Some(1_796_601_600_000));
    assert_eq!(profile.posts[1].created, None);
    assert_eq!(profile.posts[2].pk.as_deref(), Some("333"));

    assert!(parse_profile_page("<html>Log in</html>").is_none());
}

#[test]
fn a_listed_post_is_its_link_with_a_thumbnail() {
    let profile = parse_profile_page(&profile_page()).unwrap();
    let requests = listed_requests("someone", &profile.posts);
    assert_eq!(requests.len(), 3);

    let photo = &requests[0];
    assert_eq!(photo.url, "https://www.instagram.com/p/PHOTO1/");
    assert_eq!(photo.origin_url.as_deref(), Some("https://www.instagram.com/p/PHOTO1/"));
    assert_eq!(photo.status, RsRequestStatus::Unprocessed);
    assert!(photo.permanent, "the post link stays valid");
    assert_eq!(photo.thumbnail.as_ref().map(|t| t.url.as_str()), Some("https://cdn.test/photo1_640.jpg"));
    assert_eq!(photo.filename.as_deref(), Some("someone_PHOTO1.jpg"));
    assert_eq!(photo.mime.as_deref(), Some("image/jpeg"));
    assert_eq!(photo.kind, Some(RsFileType::Photo));
    assert_eq!(photo.title.as_deref(), Some("Sunset"));
    assert_eq!(photo.description.as_deref(), Some("Sunset\nat the beach"));
    assert_eq!(photo.created, Some(1_796_601_600_000));

    assert_eq!(requests[1].filename.as_deref(), Some("someone_VIDEO1.mp4"));
    assert_eq!(requests[1].kind, Some(RsFileType::Video));
    assert_eq!(requests[1].title, None);

    let carousel = &requests[2];
    assert_eq!(carousel.kind, Some(RsFileType::Album));
    assert_eq!(carousel.filename, None);
    assert_eq!(carousel.mime, None);
}

#[test]
fn reads_a_post_page_fully() {
    let page = carousel_page();
    let post = parse_post_page(&page, "CAROUSEL1").expect("the post");
    assert_eq!(post.created, Some(1_709_280_000_000));
    assert_eq!(post.items.len(), 2);
    assert_eq!(post.items[0].url, "https://cdn.test/c1_full.jpg");
    assert_eq!(post.items[0].thumbnail.as_deref(), Some("https://cdn.test/c1_p320x320.jpg"));
    assert!(!post.items[0].is_video);
    assert_eq!(post.items[1].url, "https://cdn.test/c2.mp4");
    assert!(post.items[1].is_video);
    assert_eq!(owner_of_post_page(&page, "CAROUSEL1").as_deref(), Some("someone"));

    assert!(parse_post_page(&page, "OTHER").is_none());

    let video = parse_post_page(&video_page(), "VIDEO1").unwrap();
    assert_eq!(video.items.len(), 1);
    assert_eq!(video.items[0].url, "https://cdn.test/v_720.mp4", "the widest file");
}

fn listed(code: &str) -> RsRequest {
    let profile = parse_profile_page(&profile_page()).unwrap();
    listed_requests("someone", &profile.posts)
        .into_iter()
        .find(|r| r.url.contains(code))
        .unwrap()
}

#[test]
fn resolving_a_single_post_gives_its_file() {
    let post = parse_post_page(&video_page(), "VIDEO1").unwrap();
    let mut request = listed("VIDEO1");
    // The server reads the link's content type before asking the plugins.
    request.mime = Some("text/html".into());
    let resolved = resolve(request, "someone", &post).unwrap();
    assert_eq!(resolved.status, RsRequestStatus::FinalPublic);
    assert!(!resolved.permanent, "file addresses expire");
    assert_eq!(resolved.url, "https://cdn.test/v_720.mp4");
    assert_eq!(resolved.mime.as_deref(), Some("video/mp4"));
    assert_eq!(resolved.filename.as_deref(), Some("someone_VIDEO1.mp4"));
    assert_eq!(resolved.created, Some(1_700_000_000_000), "the exact time");
    assert_eq!(resolved.thumbnail.as_ref().map(|t| t.url.as_str()), Some("https://cdn.test/video1_cover.jpg"));
    assert_eq!(resolved.origin_url.as_deref(), Some("https://www.instagram.com/p/VIDEO1/"));
}

#[test]
fn resolving_a_carousel_asks_which_file() {
    let post = parse_post_page(&carousel_page(), "CAROUSEL1").unwrap();
    let asked = resolve(listed("CAROUSEL1"), "someone", &post).unwrap();
    assert_eq!(asked.status, RsRequestStatus::NeedFileSelection);
    assert_eq!(asked.url, "https://www.instagram.com/p/CAROUSEL1/");
    let files: Vec<(&str, Option<&str>)> = asked
        .files
        .as_deref()
        .unwrap()
        .iter()
        .map(|f| (f.name.as_str(), f.mime.as_deref()))
        .collect();
    assert_eq!(
        files,
        [
            ("someone_CAROUSEL1_1.jpg", Some("image/jpeg")),
            ("someone_CAROUSEL1_2.mp4", Some("video/mp4"))
        ]
    );

    let mut chosen = asked.clone();
    chosen.status = RsRequestStatus::Unprocessed;
    chosen.selected_file = Some("someone_CAROUSEL1_2.mp4".into());
    let resolved = resolve(chosen, "someone", &post).unwrap();
    assert_eq!(resolved.status, RsRequestStatus::FinalPublic);
    assert_eq!(resolved.url, "https://cdn.test/c2.mp4");
    assert_eq!(resolved.filename.as_deref(), Some("someone_CAROUSEL1_2.mp4"));
    assert_eq!(resolved.kind, Some(RsFileType::Video));

    let mut unknown = asked;
    unknown.selected_file = Some("someone_CAROUSEL1_9.jpg".into());
    assert!(resolve(unknown, "someone", &post).is_none());
}

#[test]
fn reads_a_feed_page() {
    let feed = r#"{"items":[
      {"code":"PHOTO2","pk":"444","media_type":1,"taken_at":1600000000,"caption":{"text":"Hi"},
       "image_versions2":{"candidates":[{"url":"https://cdn.test/p2_small.jpg","width":320},{"url":"https://cdn.test/p2.jpg","width":1080}]}},
      {"code":"CAROUSEL2","pk":"555","media_type":8,"taken_at":1590000000,
       "carousel_media":[
         {"media_type":1,"image_versions2":{"candidates":[{"url":"https://cdn.test/a.jpg"}]}},
         {"media_type":1,"image_versions2":{"candidates":[{"url":"https://cdn.test/b.jpg"}]}}]}
    ],"more_available":true,"next_max_id":"555_1234"}"#;
    let (posts, next) = parse_feed(feed).unwrap();
    assert_eq!(next.as_deref(), Some("555_1234"));
    assert_eq!(posts[0].items[0].url, "https://cdn.test/p2.jpg", "the widest picture");

    let requests = post_requests("someone", &posts);
    let names: Vec<_> = requests.iter().map(|r| r.filename.clone().unwrap()).collect();
    assert_eq!(
        names,
        ["someone_PHOTO2.jpg", "someone_CAROUSEL2_1.jpg", "someone_CAROUSEL2_2.jpg"]
    );
    assert!(requests.iter().all(|r| r.status == RsRequestStatus::FinalPublic));
    assert_eq!(requests[0].created, Some(1_600_000_000_000));
    assert_eq!(requests[2].origin_url.as_deref(), Some("https://www.instagram.com/p/CAROUSEL2/"));

    let (_, last) = parse_feed(r#"{"items":[],"more_available":false,"next_max_id":"x"}"#).unwrap();
    assert_eq!(last, None);
    assert!(parse_feed("not json").is_err());
}

#[test]
fn page_keys_and_cookies() {
    assert_eq!(page_key("1234", &max_id_after("333", "1234")), "1234:333_1234");
    assert_eq!(
        parse_page_key("1234:333_1234"),
        Some(("1234".into(), "333_1234".into()))
    );
    assert_eq!(parse_page_key("1234"), None);
    assert_eq!(parse_page_key(":x"), None);
    assert_eq!(
        feed_url("1234", Some("333_1234")),
        "https://www.instagram.com/api/v1/feed/user/1234/?count=12&max_id=333_1234"
    );
    assert_eq!(cookie_header(" abc "), Some("sessionid=abc".into()));
    assert_eq!(
        cookie_header("sessionid=abc; csrftoken=x"),
        Some("sessionid=abc; csrftoken=x".into())
    );
    assert_eq!(cookie_header("  "), None);
}
