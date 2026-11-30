#!/usr/bin/env python3
"""Rebuild data/versions.json, the version list bundled in the app.

Input: a JSON list of [version, update ID, type, arch] rows (type 0 = Release, 1 = Beta, 2 = Preview), such as the one
community sites publish for Minecraft's UWP builds. Beta rows are dropped (they need a Microsoft account), as are rows
that aren't x64. For each update ID it asks Microsoft's update service (FE3) for the file locations, then reads each
file's name, size and date with a HEAD request, and keeps the package (.appx) with its SHA-1.

Usage: scripts/gather-versions.py ROWS.json [data/versions.json]

The request (BODY, DA) is taken from Riyoway/BedrockDownloader, Copyright (c) 2026 Riyoway, under the MIT licence;
its full notice is in src/fe3.rs.
"""
import base64, concurrent.futures, email.utils, html, json, re, ssl, sys, time, urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
URL = "https://fe3.delivery.mp.microsoft.com/ClientWebService/client.asmx/secured"
DA = "E:BranchReadinessLevel=CBB&amp;OSArchitecture=AMD64&amp;App=WU&amp;InstallationType=Client&amp;AppVer=10.0.17134.471&amp;OSVersion=10.0.17134.472&amp;DeviceFamily=Windows.Desktop"
BODY = (
    '<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:a="http://www.w3.org/2005/08/addressing">'
    '<s:Header><a:Action s:mustUnderstand="1">http://www.microsoft.com/SoftwareDistribution/Server/ClientWebService/GetExtendedUpdateInfo2</a:Action>'
    '<a:MessageID>urn:uuid:a68d4c75-ab85-4ca8-87db-136d281a2e28</a:MessageID><a:To s:mustUnderstand="1">{url}</a:To>'
    '<o:Security s:mustUnderstand="1" xmlns:o="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd">'
    '<Timestamp xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd"><Created>2019-01-01T00:00:00.000Z</Created><Expires>2100-01-01T00:00:00.000Z</Expires></Timestamp>'
    '<wuws:WindowsUpdateTicketsToken wsu:id="ClientMSA" xmlns:wsu="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd" xmlns:wuws="http://schemas.microsoft.com/msus/2014/10/WindowsUpdateAuthorization"><TicketType Name="AAD" Version="1.0" Policy="MBI_SSL"/></wuws:WindowsUpdateTicketsToken>'
    '</o:Security></s:Header><s:Body><GetExtendedUpdateInfo2 xmlns="http://www.microsoft.com/SoftwareDistribution/Server/ClientWebService">'
    '<updateIDs><UpdateIdentity><UpdateID>{id}</UpdateID><RevisionNumber>1</RevisionNumber></UpdateIdentity></updateIDs>'
    '<infoTypes><XmlUpdateFragmentType>FileUrl</XmlUpdateFragmentType></infoTypes><deviceAttributes>{da}</deviceAttributes>'
    '</GetExtendedUpdateInfo2></s:Body></s:Envelope>'
)

# Microsoft's update service uses a certificate from Microsoft's own root, which Linux trust stores leave out.
CTX = ssl.create_default_context(cadata=(REPO / "data/microsoft-root-ca-2011.der").read_bytes())


def retry(fn, tries=6):
    for attempt in range(tries):
        try:
            return fn()
        except Exception:
            if attempt == tries - 1:
                raise
            time.sleep(2 + attempt * 3)


def locations(update_id):
    req = urllib.request.Request(URL, data=BODY.format(url=URL, id=update_id, da=DA).encode(), headers={
        "Content-Type": "application/soap+xml; charset=utf-8",
        "User-Agent": "Windows-Update-Agent/10.0.10011.16384 Client-Protocol/1.81",
    })
    xml = retry(lambda: urllib.request.urlopen(req, timeout=30, context=CTX).read().decode())
    return [(base64.b64decode(d).hex(), html.unescape(u)) for d, u in re.findall(r"<FileDigest>(.*?)</FileDigest><Url>(.*?)</Url>", xml)]


def head(url):
    return retry(lambda: urllib.request.urlopen(urllib.request.Request(url, method="HEAD"), timeout=60).headers)


def one(row):
    version, update_id = row[0], row[1]
    for sha1, url in locations(update_id):
        h = head(url)
        name = re.search(r"filename=(.+)", h.get("Content-Disposition", ""))
        name = name.group(1).strip().strip('"') if name else ""
        if re.search(r"\.(appx|msix)(bundle)?$", name, re.I):
            return {
                "version": ".".join(str(int(p)) for p in version.split(".")),
                "update_id": update_id,
                "preview": row[2] == "2",
                "package": name,
                "size": int(h["Content-Length"]),
                "sha1": sha1,
                "date": int(email.utils.parsedate_to_datetime(h["Last-Modified"]).timestamp()),
            }
    raise RuntimeError(f"{version} ({update_id}): Microsoft offered no package")


def main():
    rows = [r for r in json.load(open(sys.argv[1])) if len(r) >= 3 and r[2] != "1" and (len(r) < 4 or r[3] == "x64")]
    out_path = Path(sys.argv[2]) if len(sys.argv) > 2 else REPO / "data/versions.json"
    with concurrent.futures.ThreadPoolExecutor(4) as ex:
        out = list(ex.map(one, rows))
    out.sort(key=lambda o: tuple(int(p) for p in o["version"].split(".")), reverse=True)
    out_path.write_text("[\n" + ",\n".join(json.dumps(o, separators=(",", ":")) for o in out) + "\n]\n")
    print(f"{len(out)} versions written to {out_path}")


if __name__ == "__main__":
    main()
