"""Decode several VINs with one request against https://data.ai-kit.net.

    python3 examples/decode_batch.py

Standard library only (urllib). VINs are the public samples from the README.
The API accepts up to 50 VINs per request, separated by ";".
"""

import json
import sys
import urllib.error
import urllib.parse
import urllib.request

BASE_URL = "https://data.ai-kit.net"
VINS = ["1HGCM82633A004352", "5YJ3E1EB1NF000001"]

form = urllib.parse.urlencode({"format": "json", "data": ";".join(VINS)}).encode()
request = urllib.request.Request(
    f"{BASE_URL}/vehicles/DecodeVINValuesBatch/",
    data=form,
    headers={"User-Agent": "nhtsa-edge-api-python-example/1.0"},
)

try:
    with urllib.request.urlopen(request, timeout=30) as response:
        body = json.load(response)
except urllib.error.HTTPError as exc:
    print(f"HTTP {exc.code}: {exc.read().decode('utf-8', 'replace')}", file=sys.stderr)
    raise SystemExit(1)

for row in body.get("Results", []):
    print(row.get("VIN"), "|", row.get("Make"), "|", row.get("Model"), "|", row.get("ModelYear"))
