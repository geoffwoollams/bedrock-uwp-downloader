//! Microsoft's Windows Update delivery service (FE3), which the Microsoft Store uses to find package files. One SOAP
//! call, GetExtendedUpdateInfo2, asks for the file locations of an update ID; release and preview builds need no
//! Microsoft account. The answer lists each file's SHA-1 and a short-lived link: the package and its block map.
//! The flow follows Riyoway/BedrockDownloader, and the request (request_body, DEVICE_ATTRIBUTES) is taken from its
//! src-tauri/src/fe3.rs, under the MIT licence:
//!
//!   Copyright (c) 2026 Riyoway
//!
//!   Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
//!   documentation files (the "Software"), to deal in the Software without restriction, including without limitation
//!   the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and
//!   to permit persons to whom the Software is furnished to do so, subject to the following conditions:
//!
//!   The above copyright notice and this permission notice shall be included in all copies or substantial portions
//!   of the Software.
//!
//!   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
//!   THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//!   AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF
//!   CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
//!   DEALINGS IN THE SOFTWARE.
use crate::net;
use base64::Engine;

const SECURED_URL: &str = "https://fe3.delivery.mp.microsoft.com/ClientWebService/client.asmx/secured";

/// A Windows 10 x64 desktop, entity-escaped for the XML body.
const DEVICE_ATTRIBUTES: &str = "E:BranchReadinessLevel=CBB&amp;OSArchitecture=AMD64&amp;App=WU&amp;InstallationType=Client&amp;AppVer=10.0.17134.471&amp;OSVersion=10.0.17134.472&amp;DeviceFamily=Windows.Desktop";

fn request_body(update_id: &str, revision: u32) -> String {
    format!(
        concat!(
            r#"<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:a="http://www.w3.org/2005/08/addressing">"#,
            r#"<s:Header><a:Action s:mustUnderstand="1">http://www.microsoft.com/SoftwareDistribution/Server/ClientWebService/GetExtendedUpdateInfo2</a:Action>"#,
            r#"<a:MessageID>urn:uuid:a68d4c75-ab85-4ca8-87db-136d281a2e28</a:MessageID><a:To s:mustUnderstand="1">{url}</a:To>"#,
            r#"<o:Security s:mustUnderstand="1" xmlns:o="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd">"#,
            r#"<Timestamp xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd"><Created>2019-01-01T00:00:00.000Z</Created><Expires>2100-01-01T00:00:00.000Z</Expires></Timestamp>"#,
            r#"<wuws:WindowsUpdateTicketsToken wsu:id="ClientMSA" xmlns:wsu="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd" xmlns:wuws="http://schemas.microsoft.com/msus/2014/10/WindowsUpdateAuthorization"><TicketType Name="AAD" Version="1.0" Policy="MBI_SSL"/></wuws:WindowsUpdateTicketsToken>"#,
            r#"</o:Security></s:Header><s:Body><GetExtendedUpdateInfo2 xmlns="http://www.microsoft.com/SoftwareDistribution/Server/ClientWebService">"#,
            r#"<updateIDs><UpdateIdentity><UpdateID>{id}</UpdateID><RevisionNumber>{rev}</RevisionNumber></UpdateIdentity></updateIDs>"#,
            r#"<infoTypes><XmlUpdateFragmentType>FileUrl</XmlUpdateFragmentType></infoTypes><deviceAttributes>{da}</deviceAttributes>"#,
            r#"</GetExtendedUpdateInfo2></s:Body></s:Envelope>"#
        ),
        url = SECURED_URL,
        id = update_id,
        rev = revision,
        da = DEVICE_ATTRIBUTES,
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileLocation {
    /// Lower-case hex.
    pub sha1: String,
    pub url: String,
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn between<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = s.find(open)? + open.len();
    let end = s[start..].find(close)? + start;
    Some(&s[start..end])
}

/// The `<FileLocation>`s of a GetExtendedUpdateInfo2 answer.
pub fn parse_locations(xml: &str) -> Vec<FileLocation> {
    xml.split("<FileLocation>")
        .skip(1)
        .filter_map(|part| {
            let digest = between(part, "<FileDigest>", "</FileDigest>")?;
            let url = unescape(between(part, "<Url>", "</Url>")?);
            let bytes = base64::engine::general_purpose::STANDARD.decode(digest.trim()).ok()?;
            Some(FileLocation { sha1: bytes.iter().map(|b| format!("{b:02x}")).collect(), url })
        })
        .collect()
}

/// Ask Microsoft for a fresh download link to the file with SHA-1 `sha1` in update `update_id`.
pub fn download_url(update_id: &str, sha1: &str) -> Result<String, String> {
    let body = request_body(update_id, 1);
    let mut last = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_secs(2 * attempt));
        }
        let resp = net::microsoft_agent()
            .post(SECURED_URL)
            .set("Content-Type", "application/soap+xml; charset=utf-8")
            .send_string(&body);
        match resp {
            Ok(r) => {
                let xml = r.into_string().map_err(|e| format!("couldn't read Microsoft's answer: {e}"))?;
                let locs = parse_locations(&xml);
                return locs
                    .into_iter()
                    .find(|l| l.sha1.eq_ignore_ascii_case(sha1))
                    .map(|l| l.url)
                    .ok_or_else(|| "Microsoft's update service didn't offer this package".to_string());
            }
            Err(ureq::Error::Status(code, _)) => return Err(format!("Microsoft's update service answered HTTP {code}")),
            Err(e) => last = format!("couldn't reach Microsoft's update service: {e}"),
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations() {
        let xml = r#"<FileLocations><FileLocation><FileDigest>oUHLzen+ADSe3ZiBD69i/mtV17o=</FileDigest><Url>http://dl.delivery.mp.microsoft.com/filestreamingservice/files/a0585ab5</Url></FileLocation><FileLocation><FileDigest>DjOXCoVbKuPaPIywtF613BpbpAI=</FileDigest><Url>http://tlu.dl.delivery.mp.microsoft.com/files/69fa?P1=1&amp;P2=404</Url></FileLocation></FileLocations>"#;
        let l = parse_locations(xml);
        assert_eq!(l.len(), 2);
        assert_eq!(l[1].sha1, "0e33970a855b2ae3da3c8cb0b45eb5dc1a5ba402");
        assert_eq!(l[1].url, "http://tlu.dl.delivery.mp.microsoft.com/files/69fa?P1=1&P2=404");
    }

    #[test]
    fn body() {
        let b = request_body("3738c248-0603-4560-abf4-fdd66e7cd852", 1);
        assert!(b.contains("<UpdateID>3738c248-0603-4560-abf4-fdd66e7cd852</UpdateID><RevisionNumber>1</RevisionNumber>"));
        assert!(b.contains("<a:To s:mustUnderstand=\"1\">https://fe3."));
    }
}
