// SPDX-License-Identifier: GPL-3.0-or-later
//! A stand-in for Ubisoft's servers: sessions, Demux with its ownership and
//! download services, and the CDN. It speaks the same messages as the engine,
//! so it shows that the parts fit together, not that Ubisoft still answers
//! this way.

use openubi_engine::proto::{demux, download, download_service, ownership};
use prost::Message;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const TICKET: &str = "session-ticket-session-ticket-session-ticket";

pub struct Product {
    pub id: u32,
    pub name: String,
    pub owned: bool,
    /// Version name and files; `None` for a copy linked from Steam.
    pub version: Option<(String, Vec<(String, Vec<u8>)>)>,
    pub cover: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct State {
    pub products: Vec<Product>,
    /// Waits before each slice, to have time to look at a download.
    pub delay: Duration,
    /// Tampers with the slices of this file.
    pub corrupt: Option<String>,
    pub cdn: HashMap<String, Vec<u8>>,
}

pub struct Server {
    pub http: String,
    pub demux: String,
    pub state: Arc<Mutex<State>>,
    pub exchanges: Arc<AtomicUsize>,
    pub slices_served: Arc<AtomicUsize>,
}

fn sha1(bytes: &[u8]) -> Vec<u8> {
    Sha1::digest(bytes).to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// Puts a product's current version on the CDN.
fn publish(state: &mut State) {
    let mut cdn = HashMap::new();
    for product in &state.products {
        if let Some(cover) = &product.cover {
            cdn.insert(format!("/assets/{}.png", product.id), cover.clone());
        }
        let Some((version, files)) = &product.version else { continue };
        let files = files
            .iter()
            .map(|(name, content)| {
                let mut file = download::File { name: name.clone(), size: content.len() as u64, ..Default::default() };
                for (i, part) in content.chunks(256 * 1024).enumerate() {
                    let packed = zstd::encode_all(part, 1).unwrap();
                    let sum = sha1(&packed);
                    file.slices.push(sha1(part));
                    file.slice_list.push(download::Slice {
                        size: part.len() as u32,
                        download_size: Some(packed.len() as u32),
                        download_sha1: Some(sum.clone()),
                        file_offset: Some(i as u64 * 256 * 1024),
                    });
                    let mut served = packed;
                    if state.corrupt.as_deref() == Some(name) {
                        *served.last_mut().unwrap() ^= 1;
                    }
                    // The older, flat layout, so that the probing is used too.
                    cdn.insert(format!("/{}/slices/{}", product.id, hex(&sum)), served);
                }
                file
            })
            .collect();
        let manifest = download::Manifest {
            chunks: vec![download::Chunk { id: 1, files, ..Default::default() }],
            compression_method: Some(download::CompressionMethod::Zstd as i32),
            version: Some(1),
            languages: ["en-US", "ru-RU"]
                .map(|l| download::Language { code: Some(l.into()), uplay_ids: vec![] })
                .to_vec(),
            ..Default::default()
        };
        let mut out = vec![0; 356];
        let mut z = flate2::write::ZlibEncoder::new(&mut out, flate2::Compression::fast());
        z.write_all(&manifest.encode_to_vec()).unwrap();
        z.finish().unwrap();
        cdn.insert(format!("/{}/manifests/{version}.manifest", product.id), out);
    }
    state.cdn = cdn;
}

impl Server {
    pub fn start(state: State) -> Server {
        let http = TcpListener::bind("127.0.0.1:0").unwrap();
        let dmx = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = Server {
            http: format!("http://{}", http.local_addr().unwrap()),
            demux: dmx.local_addr().unwrap().to_string(),
            state: Arc::new(Mutex::new(state)),
            exchanges: Default::default(),
            slices_served: Default::default(),
        };
        server.publish();
        let (state, exchanges, slices) = (server.state.clone(), server.exchanges.clone(), server.slices_served.clone());
        std::thread::spawn(move || {
            for stream in http.incoming().flatten() {
                let (state, exchanges, slices) = (state.clone(), exchanges.clone(), slices.clone());
                std::thread::spawn(move || serve_http(stream, &state, &exchanges, &slices));
            }
        });
        let (state, base) = (server.state.clone(), server.http.clone());
        std::thread::spawn(move || {
            for stream in dmx.incoming().flatten() {
                let (state, base) = (state.clone(), base.clone());
                std::thread::spawn(move || serve_demux(stream, &state, &base));
            }
        });
        server
    }

    pub fn publish(&self) {
        publish(&mut self.state.lock().unwrap());
    }
}

fn serve_http(mut stream: TcpStream, state: &Mutex<State>, exchanges: &AtomicUsize, slices: &AtomicUsize) -> Option<()> {
    let mut head = Vec::new();
    let mut buffer = [0; 4096];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut buffer).ok().filter(|n| *n > 0)?;
        head.extend_from_slice(&buffer[..n]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let path = head.split(' ').nth(1)?.split('?').next()?.to_string();
    let (status, body) = if path == "/v3/profiles/sessions" {
        exchanges.fetch_add(1, Ordering::SeqCst);
        if head.contains(&format!("t={TICKET}")) || head.contains("rm_v1 t=remember") {
            let later = (chrono::Utc::now() + chrono::Duration::hours(3)).to_rfc3339();
            let body = serde_json::json!({
                "ticket": TICKET, "sessionId": "s", "profileId": "p", "userId": "u",
                "nameOnPlatform": "DeckPlayer", "expiration": later, "rememberMeTicket": "remember",
            });
            ("200 OK", body.to_string().into_bytes())
        } else {
            ("401 Unauthorized", br#"{"message":"Ticket is expired"}"#.to_vec())
        }
    } else {
        let (found, delay) = {
            let state = state.lock().unwrap();
            (state.cdn.get(&path).cloned(), state.delay)
        };
        if path.contains("/slices/") && found.is_some() {
            slices.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(delay);
        }
        found.map_or(("404 Not Found", vec![]), |body| ("200 OK", body))
    };
    write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).ok()?;
    stream.write_all(&body).ok()
}

fn serve_demux(mut stream: TcpStream, state: &Mutex<State>, base: &str) -> Option<()> {
    let mut services: Vec<String> = Vec::new();
    loop {
        let mut len = [0; 4];
        stream.read_exact(&mut len).ok()?;
        let mut body = vec![0; u32::from_be_bytes(len) as usize];
        stream.read_exact(&mut body).ok()?;
        let up = demux::Upstream::decode(&body[..]).unwrap();
        let mut down = demux::Downstream::default();
        if let Some(req) = up.request {
            let mut rsp = demux::Rsp { request_id: req.request_id, ..Default::default() };
            if req.get_patch_info_req.is_some() {
                rsp.get_patch_info_rsp =
                    Some(demux::GetPatchInfoRsp { success: true, latest_version: 13459, ..Default::default() });
            }
            if let Some(auth) = req.authenticate_req {
                let success = auth.token.ubi_ticket.as_deref() == Some(TICKET);
                rsp.authenticate_rsp = Some(demux::AuthenticateRsp { success, ..Default::default() });
            }
            if let Some(open) = req.open_connection_req {
                services.push(open.service_name);
                rsp.open_connection_rsp =
                    Some(demux::OpenConnectionRsp { connection_id: services.len() as u32, success: true });
            }
            down.response = Some(rsp);
        } else if let Some(data) = up.push.and_then(|p| p.data) {
            let service = &services[data.connection_id as usize - 1];
            let state = state.lock().unwrap();
            let answer = match service.as_str() {
                "ownership_service" => ownership_answer(&data.data[4..], &state),
                _ => download_answer(&data.data[4..], base),
            };
            let mut framed = (answer.len() as u32).to_be_bytes().to_vec();
            framed.extend(answer);
            down.push = Some(demux::Push {
                data: Some(demux::DataMessage { connection_id: data.connection_id, data: framed }),
                ..Default::default()
            });
        } else {
            continue;
        }
        let out = down.encode_to_vec();
        stream.write_all(&(out.len() as u32).to_be_bytes()).ok()?;
        stream.write_all(&out).ok()?;
    }
}

fn ownership_answer(raw: &[u8], state: &State) -> Vec<u8> {
    let req = ownership::Upstream::decode(raw).unwrap().request.unwrap();
    let mut rsp = ownership::Rsp { request_id: req.request_id, ..Default::default() };
    if req.initialize_req.is_some() {
        let owned_games = state
            .products
            .iter()
            .map(|p| ownership::OwnedGame {
                product_id: p.id,
                owned: Some(p.owned),
                product_type: Some(0),
                configuration: Some(format!(
                    "root:\n  name: l1\n  thumb_image: {id}.png\n  start_game:\n    online:\n      executables:\n        - path:\n            relative: game.exe\nlocalizations:\n  default:\n    l1: \"{}\"\n",
                    p.name, id = p.id
                )),
                ..Default::default()
            })
            .collect();
        rsp.initialize_rsp = Some(ownership::InitializeRsp {
            success: true,
            owned_games: Some(ownership::OwnedGames { owned_games }),
            ..Default::default()
        });
    }
    if let Some(ask) = req.deprecated_get_latest_manifests_req {
        let manifests = ask
            .deprecated_product_ids
            .iter()
            .filter_map(|id| state.products.iter().find(|p| p.id == *id))
            .map(|p| ownership::deprecated_get_latest_manifests_rsp::Manifest {
                product_id: p.id,
                manifest: p.version.as_ref().map(|v| v.0.clone()),
                ..Default::default()
            })
            .collect();
        rsp.deprecated_get_latest_manifests_rsp =
            Some(ownership::DeprecatedGetLatestManifestsRsp { manifests, ..Default::default() });
    }
    if req.ownership_token_req.is_some() {
        rsp.ownership_token_rsp = Some(ownership::OwnershipTokenRsp { token: Some("token".into()), ..Default::default() });
    }
    ownership::Downstream { response: Some(rsp), ..Default::default() }.encode_to_vec()
}

fn download_answer(raw: &[u8], base: &str) -> Vec<u8> {
    use download_service as ds;
    let req = ds::Upstream::decode(raw).unwrap().request.unwrap();
    let mut rsp = ds::Rsp { request_id: req.request_id, ..Default::default() };
    match req.url_req {
        Some(urls) => {
            let url_responses = urls
                .url_requests
                .iter()
                .map(|r| ds::url_rsp::UrlResponse {
                    result: 0,
                    download_urls: r
                        .relative_file_path
                        .iter()
                        .map(|p| ds::url_rsp::DownloadUrls { urls: vec![format!("{base}/{}/{p}?sig=x", r.product_id)] })
                        .collect(),
                })
                .collect();
            rsp.url_rsp = Some(ds::UrlRsp { url_responses, ttl_seconds: 300 });
        }
        None => rsp.initialize_rsp = Some(ds::InitializeRsp { ok: true }),
    }
    ds::Downstream { response: Some(rsp) }.encode_to_vec()
}

/// Bytes that do not compress to nothing.
pub fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}
