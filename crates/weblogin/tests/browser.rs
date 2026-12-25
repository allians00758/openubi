//! Drives a real browser against a local page. Ignored by default:
//! `OPENUBI_BROWSER=/path/to/chrome cargo test -p openubi-weblogin -- --ignored`.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use openubi_weblogin::{Browser, OpenOptions, Page};

#[test]
#[ignore = "needs a browser"]
fn reads_what_a_page_stored() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buffer = [0; 4096];
            let _ = stream.read(&mut buffer);
            let body = "<script>localStorage.setItem('login', '{\"ticket\":\"t\"}')</script>signed in";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let profile = tempfile::tempdir().unwrap();
    let browser = Browser::detect().unwrap();
    let mut window = browser
        .open(&OpenOptions {
            url: format!("http://{address}/"),
            profile_dir: profile.path().join("profile"),
            headless: true,
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let page: Page = loop {
        let found = window.pages().unwrap().into_iter().find(|page| page.url.contains(&address.to_string()));
        if let Some(page) = found
            && window.local_storage(&page, "login").unwrap().is_some()
        {
            break page;
        }
        assert!(Instant::now() < deadline, "the page never stored anything");
        std::thread::sleep(Duration::from_millis(200));
    };
    assert_eq!(window.local_storage(&page, "login").unwrap().unwrap(), "{\"ticket\":\"t\"}");
    assert_eq!(window.local_storage(&page, "missing").unwrap(), None);
    window.navigate(&page, &format!("http://{address}/other")).unwrap();
    window.close().unwrap();
}
