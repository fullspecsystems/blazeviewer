#!/usr/bin/env python3
"""Check the app's documentation links against a site build or the live site."""

import argparse
from html.parser import HTMLParser
from pathlib import Path
import re
import sys
from urllib.request import Request, urlopen

SOURCE = Path(__file__).resolve().parents[1] / "crates/blaze-app-core/src/documentation.rs"
DESTINATION = re.compile(
    r"https://blazeviewer\.app(/docs/(?:[a-z0-9-]+/)*)(?:#([a-z0-9-]+))?"
)


class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids = []
        self.has_contents = False

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if "id" in attrs:
            self.ids.append(attrs["id"])
        if tag == "a" and (attrs.get("href") or "").startswith("/docs/"):
            self.has_contents = True


def check(url, public_dir):
    match = DESTINATION.fullmatch(url)
    if not match:
        raise ValueError("expected a fixed blazeviewer.app/docs/ URL")
    path, fragment = match.groups()
    if public_dir:
        html = (public_dir / path.lstrip("/") / "index.html").read_text(encoding="utf-8")
    else:
        request = Request(
            url.partition("#")[0], headers={"User-Agent": "BlazeViewer-ReleaseCheck/1.0"}
        )
        with urlopen(request, timeout=10) as response:
            if response.geturl() != request.full_url:
                raise ValueError(f"redirected to {response.geturl()}")
            html = response.read().decode("utf-8")
    page = Page()
    page.feed(html)
    page.close()
    if fragment and page.ids.count(fragment) != 1:
        raise ValueError(f"expected one matching id, found {page.ids.count(fragment)}")
    if not fragment and not page.has_contents:
        raise ValueError("no links to guides found")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--public-dir", type=Path, help="site build directory containing docs/")
    mode.add_argument("--live", action="store_true", help="check the published HTTPS pages")
    args = parser.parse_args()
    source = SOURCE.read_text(encoding="utf-8")
    links = re.findall(r'pub const \w+: &str\s*=\s*"([^"]+)";', source)
    if not links or len(links) != source.count("pub const "):
        parser.error(f"could not read all documentation constants from {SOURCE}")
    failed = False
    for url in links:
        try:
            check(url, args.public_dir)
            print(f"OK    {url}")
        except (OSError, ValueError) as error:
            print(f"FAIL  {url} ({error})", file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
