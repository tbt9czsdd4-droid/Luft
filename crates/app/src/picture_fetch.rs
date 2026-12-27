//! Downloads the picture behind a pasted link: one plain request without cookies, with a limit for
//! time and size, and a check that the answer really is a picture.

use luft_vision::RgbaImage;

use crate::link_fetch::http_agent;
use crate::link_import::PictureLink;

/// Larger pictures are not downloaded.
pub const MAX_PICTURE_BYTES: u64 = 20 * 1024 * 1024;

/// Download and decode a picture, or explain why that is not possible.
pub(crate) fn fetch_picture(link: &PictureLink) -> Result<RgbaImage, String> {
    download(link).map_err(|detail| {
        let host = &link.host;
        format!(
            "Could not load the picture from {host} ({detail}) — copy the picture itself instead \
             of its link"
        )
    })
}

fn download(link: &PictureLink) -> Result<RgbaImage, String> {
    // A secure link must not lead to an insecure one.
    let https_only = !link.url.to_ascii_lowercase().starts_with("http://");
    let response = http_agent(https_only)
        .get(&link.url)
        .header("Accept", "image/png, image/jpeg, image/webp")
        .call()
        .map_err(describe)?;
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            404 | 410 => "not found".to_owned(),
            code => format!("the website answered with HTTP {code}"),
        });
    }
    let bytes = response
        .into_body()
        .with_config()
        .limit(MAX_PICTURE_BYTES)
        .read_to_vec()
        .map_err(describe)?;
    // Only the content counts: the name and the type that the website gives can be wrong.
    RgbaImage::from_encoded_bytes(&bytes)
        .map_err(|_| "the website sent no PNG, JPEG, or WebP picture".to_owned())
}

fn describe(error: ureq::Error) -> String {
    match error {
        ureq::Error::Timeout(_) => "no answer in time".to_owned(),
        ureq::Error::BodyExceedsLimit(_) => {
            format!("it is larger than {} MB", MAX_PICTURE_BYTES / 1024 / 1024)
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::Path;
    use std::sync::mpsc::{Receiver, channel};
    use std::thread;

    use super::*;

    const BOARD: &str = "vision/cropped_brown_startpos.png";

    fn board_bytes() -> Vec<u8> {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        std::fs::read(fixtures.join(BOARD)).expect("fixture")
    }

    /// A website on this computer that gives these answers, one per request, and reports what it
    /// was asked.
    fn website(answers: Vec<(&'static str, Vec<u8>)>) -> (PictureLink, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        let (sender, requests) = channel();
        thread::spawn(move || {
            for (head, body) in answers {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut request = Vec::new();
                let mut byte = [0_u8; 1];
                while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) > 0 {
                    request.push(byte[0]);
                }
                let _ = sender.send(String::from_utf8_lossy(&request).to_lowercase());
                let length = body.len();
                let head = format!(
                    "HTTP/1.1 {head}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                );
                // The client may hang up before it has read everything.
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        let link = PictureLink {
            url: format!("http://{address}/board.png"),
            host: "example.org".to_owned(),
        };
        (link, requests)
    }

    #[test]
    fn downloads_a_picture_with_plain_requests() {
        let (link, requests) = website(vec![
            (
                "302 Found\r\nLocation: /moved.png\r\nSet-Cookie: id=1",
                Vec::new(),
            ),
            // The type that the website gives does not matter.
            ("200 OK\r\nContent-Type: text/plain", board_bytes()),
        ]);
        let image = fetch_picture(&link).expect("picture");
        let expected = RgbaImage::from_encoded_bytes(&board_bytes()).expect("fixture");
        assert_eq!(image, expected);

        let requests: Vec<String> = requests.iter().collect();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].starts_with("get /board.png "));
        assert!(requests[1].starts_with("get /moved.png "));
        for request in requests {
            assert!(!request.contains("\ncookie:") && !request.contains("\nreferer:"));
            assert!(request.contains("\nuser-agent: luft/"), "{request}");
        }
    }

    #[test]
    fn says_why_there_is_no_picture() {
        let page = b"<html>Not here</html>".to_vec();
        let too_large = vec![0; usize::try_from(MAX_PICTURE_BYTES).expect("size") + 1];
        for (head, body, reason) in [
            (
                "200 OK\r\nContent-Type: image/png",
                page.clone(),
                "sent no PNG",
            ),
            ("404 Not Found", page.clone(), "(not found)"),
            ("403 Forbidden", page, "HTTP 403"),
            ("200 OK", too_large, "larger than 20 MB"),
        ] {
            let (link, _requests) = website(vec![(head, body)]);
            let error = fetch_picture(&link).expect_err(reason);
            assert!(error.contains(reason), "{error}");
            assert!(error.contains("from example.org ("), "{error}");
        }
    }

    #[test]
    #[ignore = "requires live network access to github.com"]
    fn live_smoke_downloads_a_picture() {
        const FIXTURES: &str =
            "https://raw.githubusercontent.com/tbt9czsdd4-droid/Luft/main/tests/fixtures";
        let link = PictureLink {
            url: format!("{FIXTURES}/{BOARD}"),
            host: "raw.githubusercontent.com".to_owned(),
        };
        fetch_picture(&link).expect("live picture");
    }
}
