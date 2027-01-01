#!/usr/bin/env python3
"""Show the three newest open Phos stdlib admissions. No login required."""
import argparse
import json
import sys
from urllib.parse import urlencode
from urllib.request import urlopen

API = "https://api.github.com/repos/LukasLow/phos"
LABEL = "stdlib:admission"
OWNER_ID = 99747166  # LukasLow's stable GitHub user ID
LIMIT = 3


def pages(path, **filters):
    page = 1
    while True:
        params = urlencode(dict(filters, per_page=100, page=page))
        with urlopen(f"{API}/{path}?{params}", timeout=15) as response:
            rows = json.load(response)
            if not isinstance(rows, list):
                raise ValueError("Unexpected GitHub response")
            yield from rows
            if 'rel="next"' not in response.headers.get("Link", ""):
                return
        page += 1


def assigned_by_owner(number):
    # A previous assignment does not authorize another account to reapply it.
    approved = False
    for event in pages(f"issues/{number}/events"):
        if event.get("label", {}).get("name") == LABEL:
            approved = (event["event"] == "labeled"
                        and (event.get("actor") or {}).get("id") == OWNER_ID)
    return approved


def current_queue():
    active = []
    for item in pages("issues", state="open", labels=LABEL, sort="created", direction="desc"):
        if "pull_request" not in item or not assigned_by_owner(item["number"]):
            continue
        active.append({key: item[key] for key in ("number", "title", "html_url")})
        if len(active) == LIMIT:
            break
    return active


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true", help="Output a JSON array")
    args = parser.parse_args()
    try:
        active = current_queue()
    except (OSError, ValueError, KeyError) as error:
        sys.exit(f"Could not read the stdlib queue: {error}")
    if args.json:
        print(json.dumps(active, ensure_ascii=False))
        return
    print(f"Stdlib: {len(active)}/{LIMIT} active")
    for slot, pr in enumerate(active, 1):
        title = " ".join(pr["title"].split())
        print(f"{slot}. #{pr['number']} {title}\n   {pr['html_url']}")


if __name__ == "__main__":
    main()
