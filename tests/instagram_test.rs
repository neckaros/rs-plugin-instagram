#[allow(dead_code)]
#[path = "../src/instagram.rs"]
mod instagram;

use instagram::{
    cookie_header, day_from_accessibility, is_logged_out_page, listed_requests,
    owner_of_post_page, page_tokens, parse_post_page, parse_posts_answer, parse_profile_page,
    post_code, posts_query_body, resolve, script_urls, username_from_socials, Kind, PageTokens,
    PostsQuery,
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
    let kinds: Vec<Kind> = profile.posts.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, [Kind::Photo, Kind::Video, Kind::Carousel]);
    assert_eq!(profile.posts[0].created, Some(1_796_601_600_000));
    assert_eq!(profile.posts[1].created, None);
    assert_eq!(profile.posts[2].code, "CAROUSEL1");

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

/// A logged-in page (trimmed): its tokens and scripts.
const LOGGED_IN_PAGE: &str = r#"<html><head>
<link rel="preload" href="https://static.cdninstagram.com/rsrc.php/v4/yA/r/one&amp;two.js" as="script">
<link rel="preload" href="https://static.cdninstagram.com/rsrc.php/v4/yB/r/two.js" as="script">
<link rel="stylesheet" href="https://static.cdninstagram.com/rsrc.php/v4/yC/r/style.css">
<link rel="preload" href="https://static.cdninstagram.com/rsrc.php/v4/yB/r/two.js" as="script">
</head><body><script>{"csrf_token":"CSRF1","is_logged_out_user":false}
["LSD",[],{"token":"LSD1"},323],["DTSGInitialData",[],{"token":"DTSG1"},258]</script></body></html>"#;

#[test]
fn reads_a_logged_in_page() {
    assert_eq!(
        page_tokens(LOGGED_IN_PAGE),
        Some(PageTokens {
            csrf: "CSRF1".into(),
            lsd: "LSD1".into(),
            dtsg: "DTSG1".into()
        })
    );
    assert_eq!(page_tokens("<html></html>"), None);
    assert!(!is_logged_out_page(LOGGED_IN_PAGE));
    assert!(is_logged_out_page(r#"{"is_logged_out_user":true}"#));
    assert_eq!(
        script_urls(LOGGED_IN_PAGE),
        [
            "https://static.cdninstagram.com/rsrc.php/v4/yA/r/one&two.js",
            "https://static.cdninstagram.com/rsrc.php/v4/yB/r/two.js",
        ]
        .map(String::from),
        "scripts only, once each, in order"
    );
}

#[test]
fn finds_the_posts_query_in_the_scripts() {
    let first = r#"__d("Other",[],(function(a){a.exports="1"}),null);
__d("PolarisProfilePostsTabContentQuery_connection.graphql",[],(function(a,b,c){var e=0;}),null);
__d("PolarisProfilePostsTabContentQuery_connection$Parameters",["PolarisLinksInMediaEnabled.relayprovider","PolarisSEOIsCrawler.relayprovider","PolarisLinksInMediaEnabled.relayprovider","OtherModule"],(function(a){}),null);"#;
    let second = r#"x();
__d("PolarisProfilePostsTabContentQuery_connection_instagramRelayOperation",[],(function(a,b,c,d,e,f){e.exports="2965870004"}),null);
__d("Next",[],(function(a){a.exports="9"}),null);"#;

    let mut query = PostsQuery::default();
    query.read_script(first);
    assert_eq!(query.doc_id, None);
    assert!(!query.is_complete());
    query.read_script(second);
    assert!(query.is_complete());
    assert_eq!(query.doc_id.as_deref(), Some("2965870004"));
    assert_eq!(
        query.providers,
        Some(vec!["PolarisLinksInMediaEnabled".into(), "PolarisSEOIsCrawler".into()]),
        "the providers of the first list naming any, once each"
    );
}

#[test]
fn asks_a_page_of_posts() {
    let tokens = PageTokens {
        csrf: "C".into(),
        lsd: "L&1".into(),
        dtsg: "D:2".into(),
    };
    let providers = vec!["PolarisLinksInMediaEnabled".into(), "PolarisSEOIsCrawler".into()];
    let body = posts_query_body("29", &providers, &tokens, "some.one", Some("QVF=="));
    let fields: Vec<(String, String)> = body
        .split('&')
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap();
            (k.to_string(), decode(v))
        })
        .collect();
    let field = |name: &str| fields.iter().find(|(k, _)| k == name).unwrap().1.clone();
    assert_eq!(field("doc_id"), "29");
    assert_eq!(field("lsd"), "L&1");
    assert_eq!(field("fb_dtsg"), "D:2");
    assert_eq!(field("fb_api_req_friendly_name"), "PolarisProfilePostsTabContentQuery_connection");
    let variables: serde_json::Value = serde_json::from_str(&field("variables")).unwrap();
    assert_eq!(variables["username"], "some.one");
    assert_eq!(variables["after"], "QVF==");
    assert_eq!(variables["first"], 12);
    assert_eq!(variables["__relay_internal__pv__PolarisLinksInMediaEnabledrelayprovider"], true);
    assert_eq!(variables["__relay_internal__pv__PolarisSEOIsCrawlerrelayprovider"], false);

    let first = posts_query_body("29", &providers, &tokens, "some.one", None);
    let variables = first.split('&').find_map(|p| p.strip_prefix("variables=")).unwrap();
    let variables: serde_json::Value = serde_json::from_str(&decode(variables)).unwrap();
    assert!(variables["after"].is_null());
}

fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(&value[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn reads_a_page_of_posts() {
    let answer = r#"{"data":{"xdt_api__v1__feed__user_timeline_graphql_connection":{"edges":[
      {"node":{"code":"PHOTO2","pk":"444","media_type":1,"taken_at":1600000000,"caption":{"text":"Hi"},
       "display_uri":null,
       "image_versions2":{"candidates":[{"url":"https://cdn.test/p2.jpg","width":1080},{"url":"https://cdn.test/p2_320x320.jpg","width":320}]}},"cursor":"x"},
      {"node":{"code":"CAROUSEL2","pk":"555","media_type":8,"taken_at":1590000000,"caption":null,
       "carousel_media":[{"media_type":1,"image_versions2":{"candidates":[{"url":"https://cdn.test/a.jpg"}]}}]},"cursor":"y"}
    ],"page_info":{"end_cursor":"QVF==","has_next_page":true,"has_previous_page":false}}},"extensions":{"is_final":true}}"#;
    let (posts, next) = parse_posts_answer(answer).unwrap();
    assert_eq!(next.as_deref(), Some("QVF=="));
    let codes: Vec<_> = posts.iter().map(|p| p.code.as_str()).collect();
    assert_eq!(codes, ["PHOTO2", "CAROUSEL2"]);
    assert_eq!(posts[0].created, Some(1_600_000_000_000));
    assert_eq!(posts[0].thumbnail.as_deref(), Some("https://cdn.test/p2_320x320.jpg"));
    assert_eq!(posts[1].kind, Kind::Carousel);

    let requests = listed_requests("someone", &posts);
    assert_eq!(requests[0].url, "https://www.instagram.com/p/PHOTO2/");
    assert_eq!(requests[0].status, RsRequestStatus::Unprocessed);
    assert_eq!(requests[1].kind, Some(RsFileType::Album));

    let last = r#"{"data":{"xdt_api__v1__feed__user_timeline_graphql_connection":{"edges":[],"page_info":{"end_cursor":"Z","has_next_page":false}}}}"#;
    assert_eq!(parse_posts_answer(last).unwrap().1, None);
    assert_eq!(
        parse_posts_answer(r#"{"errors":[{"message":"Rate limit exceeded","code":1675004}]}"#),
        Err("Rate limit exceeded".to_string())
    );
    assert_eq!(
        parse_posts_answer(
            r#"{"data":{"xdt_api__v1__feed__user_timeline_graphql_connection":null},"errors":[{"message":"missing_required_variable_value"}]}"#
        ),
        Err("missing_required_variable_value".to_string()),
        "a null connection is the error, not an empty page"
    );
    assert!(parse_posts_answer("not json").is_err());
}

#[test]
fn cookies() {
    assert_eq!(cookie_header(" abc "), Some("sessionid=abc".into()));
    assert_eq!(
        cookie_header("sessionid=abc; csrftoken=x"),
        Some("sessionid=abc; csrftoken=x".into())
    );
    assert_eq!(cookie_header("  "), None);
}
