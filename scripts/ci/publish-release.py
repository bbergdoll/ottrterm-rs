#!/usr/bin/env python3
"""Create a release for an existing tag and attach files, on Gitea or GitHub.

    publish-release.py API_URL OWNER/REPO TAG FILE...

API_URL is e.g. https://api.github.com, or a Gitea server's /api/v1. The token is
read from RELEASE_TOKEN. The release stays a draft until every file is attached. A
draft left by a failed run is completed; a published release is left alone.
"""

import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request


def request(method, url, data=None, content_type="application/json"):
    if data is not None and not isinstance(data, bytes):
        data = json.dumps(data).encode()
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("Authorization", "token " + os.environ["RELEASE_TOKEN"])
    req.add_header("Accept", "application/json")
    req.add_header("User-Agent", "release-script")
    if data is not None:
        req.add_header("Content-Type", content_type)
    try:
        with urllib.request.urlopen(req, timeout=600) as response:
            body = response.read()
    except urllib.error.HTTPError as error:
        detail = error.read().decode(errors="replace")[:500]
        sys.exit(f"::error::{method} {url}: HTTP {error.code}: {detail}")
    return json.loads(body) if body else None


def find_release(releases, tag):
    """Drafts are only in the list, not in releases/tags/TAG."""
    page = 1
    while True:
        found = request("GET", f"{releases}?page={page}&limit=50&per_page=50")
        if not found:
            return None
        for release in found:
            if release["tag_name"] == tag:
                return release
        page += 1


def main():
    if len(sys.argv) < 5:
        sys.exit(__doc__)
    api, repo, tag, *files = sys.argv[1:]
    if not os.environ.get("RELEASE_TOKEN"):
        sys.exit("::error::RELEASE_TOKEN is not set.")
    releases = f"{api.rstrip('/')}/repos/{repo}/releases"

    release = find_release(releases, tag)
    if release and not release["draft"]:
        print(f"{tag} is already published; leaving it alone.")
        return
    if not release:
        release = request(
            "POST", releases, {"tag_name": tag, "name": tag, "draft": True}
        )
    this = f"{releases}/{release['id']}"
    on_github = urllib.parse.urlsplit(api).hostname == "api.github.com"
    for asset in release.get("assets") or []:
        base = releases if on_github else this
        request("DELETE", f"{base}/assets/{asset['id']}")

    upload = f"{this}/assets"
    if on_github:
        upload = release["upload_url"].split("{")[0]
    for path in files:
        name = os.path.basename(path)
        with open(path, "rb") as file:
            data = file.read()
        request(
            "POST",
            f"{upload}?name={urllib.parse.quote(name)}",
            data,
            "application/octet-stream",
        )
        print(f"Attached {name}")
    request("PATCH", this, {"draft": False})
    print(f"Published {tag}")


if __name__ == "__main__":
    main()
