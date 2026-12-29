//! The HTTP client of FAL for the lookups of online media (oEmbed, preview images), with the
//! defaults of `$GLOBALS['TYPO3_CONF_VARS']['HTTP']`.

use std::time::Duration;

use typo3_resource::online_media::{HttpAnswer, HttpClient};

#[derive(Debug)]
pub struct UreqClient(ureq::Agent);

impl Default for UreqClient {
    fn default() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            // upstream waits forever, but here one request blocks the worker thread of all
            .timeout_global(Some(Duration::from_secs(30)))
            .max_redirects(5)
            .user_agent("TYPO3")
            .build();
        Self(config.into())
    }
}

impl HttpClient for UreqClient {
    fn get(&self, url: &str) -> Result<Option<Vec<u8>>, typo3_resource::Error> {
        let body = self
            .0
            .get(url)
            .call()
            .and_then(|mut response| response.body_mut().read_to_vec());
        Ok(body.ok())
    }

    fn request(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpAnswer, String> {
        let request = headers
            .iter()
            .fold(self.0.get(url), |request, (name, value)| {
                request.header(*name, *value)
            });
        let mut response = request.call().map_err(|error| error.to_string())?;
        let content_type = response.headers().get_all("content-type").iter();
        Ok(HttpAnswer {
            status: response.status().as_u16(),
            content_type: content_type
                .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
                .collect(),
            body: response
                .body_mut()
                .read_to_vec()
                .map_err(|error| error.to_string())?,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn returns_bodies_of_successful_requests_only() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut requests = String::new();
            for status in ["200 OK", "404 Not Found"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0; 1024];
                let length = stream.read(&mut buffer).unwrap();
                requests.push_str(&String::from_utf8_lossy(&buffer[..length]));
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
                )
                .unwrap();
            }
            requests
        });
        let client = UreqClient::default();
        let url = format!("http://{address}/oembed?url=a%2Fb");
        assert_eq!(client.get(&url).unwrap(), Some(b"{}".to_vec()));
        assert_eq!(client.get(&url).unwrap(), None);
        let requests = server.join().unwrap().to_lowercase();
        assert!(requests.starts_with("get /oembed?url=a%2fb "));
        assert!(requests.contains("user-agent: typo3\r\n"));
    }
}
