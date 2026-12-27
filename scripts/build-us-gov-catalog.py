#!/usr/bin/env python3
"""Build a catalog of 500 US federal government open datasets.

Sources
  * data.gov catalog search (https://catalog.data.gov/search returns JSON; the legacy
    CKAN endpoint /api/3/action/package_search now answers 404). Only records whose
    organization_type is "Federal Government" are kept.
  * Official agency pages for the seed entries (US DOL OFLC disclosure data).

Every landing_url and download_or_api_url is checked over HTTP. Entries whose URLs
return 404/410 or fail DNS are dropped; 403/429/timeouts caused by bot filtering are
kept and recorded in http_status.

Usage
  python3 scripts/build-us-gov-catalog.py              # harvest, verify, write outputs
  python3 scripts/build-us-gov-catalog.py --offline    # rebuild outputs from the cached verified pool

Outputs
  data/sources/us-government-datasets.json
  docs/US-GOVERNMENT-DATASETS.md
Cache (not committed): .cache/us-gov-catalog/ under the repo root.
"""
import argparse
import concurrent.futures as cf
import datetime as dt
import html
import json
import os
import re
import sys
import time
from collections import Counter, defaultdict
from urllib.parse import urlparse
from zoneinfo import ZoneInfo

import requests

UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36"
SEARCH = "https://catalog.data.gov/search"
TARGET = 500
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CACHE = os.path.join(ROOT, ".cache", "us-gov-catalog")
OUT_JSON = os.path.join(ROOT, "data", "sources", "us-government-datasets.json")
OUT_MD = os.path.join(ROOT, "docs", "US-GOVERNMENT-DATASETS.md")
CT = ZoneInfo("America/Chicago")

# (query, org_slug or None, category hint)
QUERIES = [
    ("foreign labor certification disclosure", None, "labor-immigration"),
    ("labor condition application", "dol", "labor-immigration"),
    ("unemployment insurance", None, "labor-employment"),
    ("employment wages occupation", None, "labor-employment"),
    ("occupational employment statistics", "dol-bls", "labor-employment"),
    ("consumer price index", None, "economy-finance"),
    ("job openings labor turnover", None, "labor-employment"),
    ("workplace injury illness", None, "safety"),
    ("OSHA enforcement", None, "safety"),
    ("wage and hour compliance", None, "labor-employment"),
    ("EDGAR", "sec", "business-securities"),
    ("financial statement data sets", "sec", "business-securities"),
    ("investment adviser", "sec", "business-securities"),
    ("company", "sec", "business-securities"),
    ("American Community Survey", None, "census-demographics"),
    ("population estimates", "census", "census-demographics"),
    ("county business patterns", None, "business-economy"),
    ("economic census", None, "business-economy"),
    ("business dynamics statistics", None, "business-economy"),
    ("international trade imports exports", "census", "business-economy"),
    ("census", "census", "census-demographics"),
    ("TIGER shapefile", "census", "geospatial"),
    ("household pulse survey", None, "census-demographics"),
    ("small business", "sba", "business-economy"),
    ("loans", "sba", "business-economy"),
    ("CDC", "cdc", "health"),
    ("health", "cdc", "health"),
    ("mortality", None, "health"),
    ("COVID-19", "cdc", "health"),
    ("Medicare", "cms", "health"),
    ("hospital", "cms", "health"),
    ("nursing home", None, "health"),
    ("Medicaid", "cms", "health"),
    ("provider", "cms", "health"),
    ("drug", "fda", "health"),
    ("food recall", "fda", "health"),
    ("adverse event", "fda", "health"),
    ("medical device", "fda", "health"),
    ("health", "hhs", "health"),
    ("NIH", "nih", "health"),
    ("clinical trials", None, "health"),
    ("vehicle", "dot-nhtsa", "transportation"),
    ("recall", "dot-nhtsa", "transportation"),
    ("crash", "dot-nhtsa", "transportation"),
    ("airline", "dot", "transportation"),
    ("airport", "dot-faa", "transportation"),
    ("aviation", "faa", "transportation"),
    ("freight", "dot", "transportation"),
    ("transportation", "dot-bts", "transportation"),
    ("transit", "dot", "transportation"),
    ("highway", "dot", "transportation"),
    ("railroad", "dot", "transportation"),
    ("transportation", "dot", "transportation"),
    ("electricity", "eia", "energy"),
    ("energy", "eia", "energy"),
    ("petroleum", "eia", "energy"),
    ("natural gas", "eia", "energy"),
    ("energy", "doe", "energy"),
    ("renewable", "doe", "energy"),
    ("alternative fuel stations", None, "energy"),
    ("air quality", "epa", "environment"),
    ("toxic release inventory", None, "environment"),
    ("emissions", "epa", "environment"),
    ("water quality", "epa", "environment"),
    ("superfund", None, "environment"),
    ("facility registry", "epa", "environment"),
    ("environment", "epa", "environment"),
    ("climate", "noaa", "environment"),
    ("weather", "noaa", "environment"),
    ("ocean", "noaa", "environment"),
    ("fisheries", "noaa", "environment"),
    ("storm events", None, "environment"),
    ("agriculture", "usda", "agriculture-food"),
    ("crop", "usda", "agriculture-food"),
    ("food prices", "usda", "agriculture-food"),
    ("nutrition", "usda", "agriculture-food"),
    ("food", "usda", "agriculture-food"),
    ("SNAP", "usda", "agriculture-food"),
    ("rural", "usda", "agriculture-food"),
    ("forest", "usda", "agriculture-food"),
    ("education", "ed", "education"),
    ("college scorecard", None, "education"),
    ("school", "ed", "education"),
    ("civil rights data collection", None, "education"),
    ("student", "ed", "education"),
    ("Treasury", "treasury", "economy-finance"),
    ("interest rates", "treasury", "economy-finance"),
    ("debt", "treasury", "economy-finance"),
    ("bank", "fdic", "economy-finance"),
    ("bank", "federal-reserve", "economy-finance"),
    ("credit union", "ncua", "economy-finance"),
    ("consumer complaint", "cfpb", "economy-finance"),
    ("HMDA", None, "housing"),
    ("housing", "hud", "housing"),
    ("fair market rents", None, "housing"),
    ("mortgage", None, "housing"),
    ("patent", "uspto", "science-patents"),
    ("trademark", "uspto", "science-patents"),
    ("science", "nsf", "science-patents"),
    ("research", "nsf", "science-patents"),
    ("product recall", "cpsc", "safety"),
    ("consumer product", "cpsc", "safety"),
    ("immigration", "dhs-uscis", "labor-immigration"),
    ("naturalization", None, "labor-immigration"),
    ("border", "dhs", "labor-immigration"),
    ("homeland security", "dhs", "safety"),
    ("FEMA disaster", None, "safety"),
    ("disaster declarations", None, "safety"),
    ("federal spending", None, "government-spending"),
    ("contracts", "gsa", "government-spending"),
    ("federal procurement", None, "government-spending"),
    ("federal employees", "opm", "government-spending"),
    ("earthquake", "usgs", "geospatial"),
    ("water", "usgs", "geospatial"),
    ("mineral", "usgs", "geospatial"),
    ("geology", "usgs", "geospatial"),
    ("national map", "usgs", "geospatial"),
    ("crime", "doj", "justice-safety"),
    ("justice", "doj", "justice-safety"),
    ("prison", "doj", "justice-safety"),
    ("FBI crime", None, "justice-safety"),
    ("veterans", "va", "health"),
    ("national park visitors", None, "other"),
    ("social security", "ssa", "economy-finance"),
    ("baby names", None, "census-demographics"),
    ("tax statistics", "irs", "economy-finance"),
    ("exempt organizations", "irs", "economy-finance"),
    ("campaign finance", "fec", "government-spending"),
    ("election", "fec", "government-spending"),
    ("communications broadband", "fcc", "other"),
    ("NASA", "nasa", "science-patents"),
    ("grants", "hhs", "government-spending"),
    ("trade", "usitc", "business-economy"),
    ("postal", "usps", "other"),
    ("library", "loc", "other"),
]

ORG_CATEGORY = {
    "dol": "labor-employment", "dol-bls": "labor-employment", "dol-eta": "labor-employment",
    "dol-osha": "safety", "eeoc": "labor-employment", "nlrb": "labor-employment", "fmcs": "labor-employment",
    "sec": "business-securities", "sba": "business-economy", "usitc": "business-economy", "ftc": "business-economy",
    "census": "census-demographics",
    "cdc": "health", "cms": "health", "fda": "health", "hhs": "health", "nih": "health", "ahrq": "health",
    "samhsa": "health", "hrsa": "health", "va": "health",
    "dot": "transportation", "dot-nhtsa": "transportation", "dot-faa": "transportation", "dot-bts": "transportation",
    "dot-fhwa": "transportation", "dot-fmcsa": "transportation", "dot-fra": "transportation", "dot-fta": "transportation",
    "ntsb": "transportation",
    "eia": "energy", "doe": "energy", "nrc": "energy", "ferc": "energy",
    "epa": "environment", "noaa": "environment", "doc-noaa": "environment",
    "usda": "agriculture-food",
    "ed": "education", "nces": "education",
    "treasury": "economy-finance", "fdic": "economy-finance", "federal-reserve": "economy-finance",
    "ncua": "economy-finance", "cfpb": "economy-finance", "irs": "economy-finance", "ssa": "economy-finance",
    "fhfa": "housing", "hud": "housing",
    "uspto": "science-patents", "nsf": "science-patents", "nasa": "science-patents", "nist": "science-patents",
    "cpsc": "safety", "fema": "safety", "dhs": "safety",
    "dhs-uscis": "labor-immigration", "uscis": "labor-immigration",
    "gsa": "government-spending", "opm": "government-spending", "usaspending": "government-spending", "fec": "government-spending",
    "usgs": "geospatial", "doi": "geospatial",
    "doj": "justice-safety", "fbi": "justice-safety",
}

CATEGORY_FIT = {
    "labor-employment": "Employer, wage and occupation baselines for job-market snapshots and labor-market lead scoring.",
    "labor-immigration": "Employer sponsorship and immigration case data; useful for job-seeker products (H-1B/PERM sponsors) and employer leads.",
    "business-securities": "Company filings and identifiers for business enrichment and B2B lead lists.",
    "business-economy": "Business counts, trade and firm dynamics for market sizing and lead targeting.",
    "census-demographics": "Demographic denominators for joining local snapshots by state, county, tract or ZIP.",
    "health": "Provider, facility and public-health reference tables that compress well into offline snapshots.",
    "transportation": "Vehicle, carrier, crash and travel reference data; extends the vehicle datasets already served at the edge.",
    "energy": "Energy prices, generation and infrastructure series for dashboards and offline lookups.",
    "environment": "Facility, emissions and climate observations for location-based enrichment.",
    "agriculture-food": "Food, crop and nutrition tables for reference lookups and price snapshots.",
    "education": "School and college reference data for institution lookup and comparison tools.",
    "economy-finance": "Macro, banking and price series for financial context and trend snapshots.",
    "housing": "Housing, rent and mortgage data for local market snapshots and lead qualification.",
    "science-patents": "Patent, research and science reference data for company and technology enrichment.",
    "safety": "Recalls, inspections and incident records for safety lookups by product, employer or place.",
    "government-spending": "Federal awards, contracts and workforce data for public-sector lead discovery.",
    "geospatial": "Boundaries, hazards and earth-science layers for geocoding and spatial joins in offline snapshots.",
    "justice-safety": "Crime and justice statistics for place-based context.",
    "other": "Public reference data that can be snapshotted for offline or edge lookups.",
}

PERIODICITY = {
    "R/PT1S": "continuous", "R/PT1M": "every minute", "R/PT1H": "hourly", "R/P1D": "daily",
    "R/P1W": "weekly", "R/P2W": "biweekly", "R/P1M": "monthly", "R/P3M": "quarterly",
    "R/P6M": "semiannual", "R/P1Y": "annual", "R/P2Y": "biennial", "R/P3Y": "every three years",
    "R/P4Y": "every four years", "R/P5Y": "every five years", "R/P10Y": "every ten years",
    "irregular": "irregular", "asNeeded": "as needed", "annually": "annual", "annual": "annual",
}

FORMAT_BY_EXT = {
    "csv": "CSV", "json": "JSON", "geojson": "GeoJSON", "xml": "XML", "zip": "ZIP", "xlsx": "XLSX", "xls": "XLS",
    "txt": "TXT", "pdf": "PDF", "tsv": "TSV", "parquet": "Parquet", "gz": "GZ", "shp": "SHP", "rdf": "RDF",
    "kml": "KML", "nc": "NetCDF", "html": "HTML", "htm": "HTML", "doc": "DOC", "docx": "DOCX",
}
DATA_FORMATS = {"CSV", "JSON", "GeoJSON", "XML", "ZIP", "XLSX", "XLS", "TXT", "TSV", "Parquet", "GZ", "SHP", "RDF", "KML", "NetCDF", "API"}

BAD_TITLE = re.compile(
    r"\b(guidelines?|template|webinar|newsletter|brochure|fact ?sheets?|handbook|"
    r"user'?s? guide|manual|tutorial|presentation|slides|poster|proceedings|agenda|minutes|"
    r"strategic plan|annual report|report to congress|bibliography|glossary|privacy impact|"
    r"submission|instructions|toolkit|faqs?|frequently asked|policy|directive|memorandum)\b",
    re.I,
)
NON_DATA = re.compile(
    r"3d model|visualization|methodology for|leadership directory|publications library|official \d{4} census website|"
    r"list of ssa approved forms|inventory of super intelligence|apartments - |cost savings/avoidance|"
    r"report on state legislation|used in paper|press releases",
    re.I,
)
TIGER = re.compile(r"tiger/line|tiger line|cartographic boundary", re.I)


def now_ct():
    return dt.datetime.now(CT).replace(microsecond=0).isoformat()


def session():
    s = requests.Session()
    s.headers.update({"User-Agent": UA, "Accept-Language": "en-US,en;q=0.9"})
    return s


def clean_text(s, limit=220):
    if not s:
        return None
    s = html.unescape(re.sub(r"<[^>]+>", " ", str(s)))
    s = re.sub(r"\s+", " ", s).strip()
    if not s:
        return None
    m = re.match(r"(.+?[.!?])(\s|$)", s)
    if m and len(m.group(1)) <= limit:
        s = m.group(1)
    if len(s) > limit:
        s = s[: limit - 1].rsplit(" ", 1)[0] + "..."
    return s


def slugify(s):
    s = re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")
    return s[:90].strip("-")


def norm_series(title):
    t = title.lower()
    t = re.sub(r"\b(19|20)\d{2}-\d{2}-\d{2}\b", " ", t)
    t = re.sub(r"\b(fy ?)?(19|20)\d{2}(\s*[-/]\s*((19|20)?\d{2,4}))?\b", " ", t)
    t = re.sub(r"\bq[1-4]\b|\bquarter [1-4]\b|\bv\d+(\.\d+)*\b|\bversion \d+\b", " ", t)
    t = re.sub(r"\b(january|february|march|april|may|june|july|august|september|october|november|december)\b", " ", t)
    t = re.sub(r"\bmort\d{4}", "mort", t)
    t = re.sub(r"[^a-z0-9]+", " ", t).strip()
    t = re.sub(r"\s*\bdataset$", "", t)
    if "shuttle radar topography mission" in t:
        t = re.sub(r"\s*\b(\d+ arc second|netcdf|number|v\d+)\b", " ", t)
        t = re.sub(r"\s+", " ", t).strip()
    return t


def fmt_of(dist):
    f = (dist.get("format") or "").strip()
    url = dist.get("downloadURL") or dist.get("accessURL") or ""
    mt = (dist.get("mediaType") or "").lower()
    if f and f.upper() in ("XLS", "XLSX", "CSV", "JSON", "XML", "ZIP", "PDF", "TXT", "API", "HTML", "GEOJSON", "TSV", "RDF"):
        return "GeoJSON" if f.upper() == "GEOJSON" else f.upper()
    ext = os.path.splitext(urlparse(url).path)[1].lstrip(".").lower()
    if ext in FORMAT_BY_EXT:
        return FORMAT_BY_EXT[ext]
    for key, val in [("csv", "CSV"), ("json", "JSON"), ("zip", "ZIP"), ("spreadsheetml", "XLSX"), ("ms-excel", "XLS"),
                     ("xml", "XML"), ("pdf", "PDF"), ("text/plain", "TXT"), ("text/html", "HTML")]:
        if key in mt:
            return val
    if not dist.get("downloadURL") and dist.get("accessURL") and re.search(r"/api/|api\.|/rest/|featureserver|mapserver|wms|wfs", dist["accessURL"], re.I):
        return "API"
    return None


SCORE = {"CSV": 10, "JSON": 9, "GeoJSON": 8, "ZIP": 7, "XLSX": 7, "API": 7, "XLS": 6, "TSV": 6, "Parquet": 6,
         "XML": 5, "GZ": 5, "TXT": 4, "SHP": 4, "RDF": 3, "KML": 3, "NetCDF": 3, "HTML": 1, "PDF": 0}


def pick_distribution(dists):
    best, best_score = None, -1
    for d in dists or []:
        url = d.get("downloadURL") or d.get("accessURL")
        if not url or not str(url).startswith("http"):
            continue
        f = fmt_of(d)
        score = SCORE.get(f, 2) + (1 if d.get("downloadURL") else 0)
        if score > best_score:
            best, best_score = (url, f), score
    return best


def all_formats(dists):
    out = []
    for d in dists or []:
        f = fmt_of(d)
        if f and f not in out:
            out.append(f)
    return out


def is_api(d):
    if fmt_of(d) == "API":
        return True
    u = d.get("accessURL")
    return bool(u and not d.get("downloadURL") and re.search(r"api|rest|service", u, re.I))


KEYWORD_CATEGORY = [
    ("energy", re.compile(r"\b(electricity|electric power|petroleum|natural gas|motor fuel|fuel prices?|energy consumption|renewable energy|solar (radiation|energy)|wind (energy|power)|biofuel|alternative fuel|power plants?|crude oil|gasoline)\b", re.I)),
    ("safety", re.compile(r"\b(osha|workplace (injury|injuries|safety)|occupational injur\w*|product recalls?|consumer product safety|recalls?|disaster declarations?|mine safety)\b", re.I)),
    ("government-spending", re.compile(r"\b(usaspending|federal spending|federal awards?|contract awards?|procurement|grants? awarded|budget tables)\b", re.I)),
    ("labor-immigration", re.compile(r"\b(immigration|immigrants?|uscis|naturalization|refugees?|nonimmigrant)\b", re.I)),
    ("geospatial", re.compile(r"\b(usgs|earthquakes?|national map|elevation|lidar|watershed boundaries)\b", re.I)),
    ("science-patents", re.compile(r"\b(patents?|trademarks?)\b", re.I)),
]


def categorize(org_slug, title, desc, hint):
    text = (title + " " + (desc or "")).lower()
    for cat, rx in KEYWORD_CATEGORY:
        if rx.search(title or ""):
            return cat
    if org_slug in ("dol", "dol-eta") and re.search(r"foreign labor|labor condition|perm|h-2a|h-2b|prevailing wage|cw-1", text):
        return "labor-immigration"
    if org_slug == "dol" and re.search(r"osha|injur|inspection", text):
        return "safety"
    if org_slug == "census" and re.search(r"tiger|boundary|shapefile|gazetteer", text):
        return "geospatial"
    if org_slug == "census" and re.search(r"business|economic|trade|industry|firm|enterprise", text):
        return "business-economy"
    if org_slug in ORG_CATEGORY:
        return ORG_CATEGORY[org_slug]
    return hint or "other"


def landing_of(lp):
    """landingPage is a URL string in some records and a dcat Document object in others."""
    if isinstance(lp, str):
        return lp.strip() or None
    if isinstance(lp, dict):
        for k in ("accessURL", "@id", "downloadURL", "url"):
            v = lp.get(k)
            if isinstance(v, str) and v.startswith("http"):
                return v.strip()
    if isinstance(lp, list):
        for item in lp:
            v = landing_of(item)
            if v:
                return v
    return None


def harvest(s, pages_per_query=3):
    os.makedirs(CACHE, exist_ok=True)
    pool, hints = {}, {}
    for q, org, hint in QUERIES:
        after = None
        for _page in range(pages_per_query):
            params = {"q": q, "per_page": 100}
            if org:
                params["org_slug"] = org
            if after:
                params["after"] = after
            d = None
            for attempt in range(3):
                try:
                    r = s.get(SEARCH, params=params, headers={"Accept": "application/json"}, timeout=60)
                    if r.status_code == 200:
                        d = r.json()
                        break
                except (requests.RequestException, ValueError):
                    pass
                time.sleep(2 + attempt * 3)
            if d is None:
                print("search failed", q, file=sys.stderr)
                break
            res = d.get("results") or []
            for x in res:
                o = x.get("organization") or {}
                if o.get("organization_type") != "Federal Government":
                    continue
                slug = x.get("slug")
                if not slug or x.get("type") not in (None, "dataset"):
                    continue
                pool.setdefault(slug, x)
                hints.setdefault(slug, hint)
            after = d.get("after")
            if not res or not after:
                break
            time.sleep(0.3)
        print("harvest %r org=%s pool=%d" % (q, org, len(pool)), file=sys.stderr)
    with open(os.path.join(CACHE, "pool.json"), "w") as f:
        json.dump({"pool": pool, "hints": hints}, f)
    return pool, hints


def curl_status(url, headers):
    """Some .gov hosts (for example dol.gov) reject Python's TLS fingerprint but serve curl.
    Retry once with curl so a live file is not recorded as blocked."""
    import shutil
    import subprocess
    if not shutil.which("curl"):
        return None
    cmd = ["curl", "-sS", "-L", "--compressed", "-o", "/dev/null", "-w", "%{http_code}", "--max-time", "40",
           "-A", UA, "-H", "Accept: */*", "-H", "Accept-Language: en-US,en;q=0.9", "-r", "0-2047"]
    if headers.get("Referer"):
        cmd += ["-e", headers["Referer"]]
    cmd.append(url)
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, timeout=60).stdout.strip()
        code = int(out[-3:]) if out[-3:].isdigit() else None
        return 200 if code == 416 else code
    except Exception:
        return None


def check_url(s, url):
    headers = {"Accept": "*/*"}
    if urlparse(url).netloc.endswith("dol.gov"):
        headers["Referer"] = "https://www.dol.gov/agencies/eta/foreign-labor/performance"
    try:
        r = s.head(url, headers=headers, allow_redirects=True, timeout=25)
        if 200 <= r.status_code < 400:
            return r.status_code
    except requests.RequestException:
        pass
    h2 = dict(headers)
    h2["Range"] = "bytes=0-2047"
    try:
        with s.get(url, headers=h2, allow_redirects=True, timeout=30, stream=True) as r:
            code = r.status_code
            next(r.iter_content(2048), b"")
        if code == 416:
            return 200
        if code in (401, 403, 406):
            c = curl_status(url, headers)
            if c is not None and 200 <= c < 400:
                return c
        return code
    except requests.exceptions.SSLError:
        return "ssl-error"
    except requests.exceptions.ConnectionError as e:
        msg = str(e)
        if "Name or service not known" in msg or "NameResolutionError" in msg or "nodename nor servname" in msg:
            return "dns-failure"
        return "conn-error"
    except requests.exceptions.Timeout:
        return "timeout"
    except requests.RequestException:
        return "conn-error"


SOFT_OK = {401, 403, 405, 406, 429, 500, 502, 503, 504, "timeout", "conn-error", "ssl-error"}


def status_ok(st):
    return (isinstance(st, int) and 200 <= st < 400) or st in SOFT_OK


def build_candidates(pool, hints):
    cands = []
    series_seen = set()
    tiger_kept = 0
    for slug, x in pool.items():
        dc = x.get("dcat") or {}
        title = (x.get("title") or dc.get("title") or "").strip()
        if not title or BAD_TITLE.search(title) or NON_DATA.search(title):
            continue
        if (x.get("access_level") or dc.get("accessLevel") or "public") not in ("public", ""):
            continue
        org = x.get("organization") or {}
        dists = dc.get("distribution") or []
        pick = pick_distribution(dists)
        landing = landing_of(dc.get("landingPage")) or ("https://catalog.data.gov/dataset/" + slug)
        if not str(landing).startswith("http"):
            continue
        if TIGER.search(title):
            if tiger_kept >= 2:
                continue
            tiger_kept += 1
        key = (org.get("slug"), norm_series(title))
        if key in series_seen:
            continue
        series_seen.add(key)
        desc = clean_text(dc.get("description") or x.get("description"))
        formats = all_formats(dists)
        dl = pick[0] if pick else None
        has_dl = any(d.get("downloadURL") for d in dists)
        has_api = any(is_api(d) for d in dists)
        access = "both" if has_dl and has_api else "API" if has_api else "bulk" if has_dl else None
        cat = categorize(org.get("slug"), title, desc, hints.get(slug))
        data_score = 0
        if pick and pick[1] in DATA_FORMATS:
            data_score += 3
        if dl:
            data_score += 1
        if dc.get("landingPage"):
            data_score += 1
        cands.append({
            "id": slugify(slug),
            "title": re.sub(r"\s+", " ", title),
            "agency": org.get("name"),
            "category": cat,
            "description": desc,
            "landing_url": landing,
            "download_or_api_url": dl,
            "formats": formats or None,
            "access": access,
            "license": dc.get("license") or None,
            "update_cadence": PERIODICITY.get(dc.get("accrualPeriodicity"), dc.get("accrualPeriodicity") or None),
            "data_gov_id": dc.get("identifier") or None,
            "data_gov_slug": slug,
            "fit_notes": CATEGORY_FIT.get(cat, CATEGORY_FIT["other"]),
            "_score": data_score,
            "_pop": x.get("popularity") or 0,
            "_org": org.get("slug"),
        })
    return cands


DOL_LANDING = "https://www.dol.gov/agencies/eta/foreign-labor/performance"
DOL_AGENCY = "U.S. Department of Labor, Employment and Training Administration, Office of Foreign Labor Certification"
LCA_FIT = "Employer sponsorship records for H-1B/H-1B1/E-3 roles; core input for job-seeker products that flag sponsoring employers."
SEEDS = [
    ("dol-oflc-lca-disclosure-data-fy2026-q1", "DOL OFLC LCA Disclosure Data FY2026 Q1 (H-1B, H-1B1, E-3)",
     "Case-level disclosure file of Labor Condition Applications (H-1B, H-1B1 and E-3) for FY2026 Q1, with employer, worksite, job title, wage and decision.",
     "https://www.dol.gov/media/LCA_Disclosure_Data_FY2026_Q1.xlsx", "office-of-foreign-labor-certification-oflc-case-disclosure-data",
     LCA_FIT),
    ("dol-oflc-lca-disclosure-data-fy2026-q2", "DOL OFLC LCA Disclosure Data FY2026 Q2 (H-1B, H-1B1, E-3)",
     "Case-level disclosure file of Labor Condition Applications (H-1B, H-1B1 and E-3) for FY2026 Q2, with employer, worksite, job title, wage and decision.",
     "https://www.dol.gov/media/LCA_Disclosure_Data_FY2026_Q2.xlsx", "office-of-foreign-labor-certification-oflc-case-disclosure-data",
     LCA_FIT),
    ("dol-oflc-lca-disclosure-data-fy2026-q3", "DOL OFLC LCA Disclosure Data FY2026 Q3 (H-1B, H-1B1, E-3)",
     "Case-level disclosure file of Labor Condition Applications (H-1B, H-1B1 and E-3) for FY2026 Q3, with employer, worksite, job title, wage and decision.",
     "https://www.dol.gov/media/LCA_Disclosure_Data_FY2026_Q3.xlsx", "office-of-foreign-labor-certification-oflc-case-disclosure-data",
     LCA_FIT),
    ("dol-oflc-lca-disclosure-data-fy2026-q4", "DOL OFLC LCA Disclosure Data FY2026 Q4 (H-1B, H-1B1, E-3)",
     "Case-level disclosure file of Labor Condition Applications (H-1B, H-1B1 and E-3) for FY2026 Q4, with employer, worksite, job title, wage and decision.",
     "https://www.dol.gov/media/LCA_Disclosure_Data_FY2026_Q4.xlsx", "office-of-foreign-labor-certification-oflc-case-disclosure-data",
     LCA_FIT),
    ("dol-oflc-lca-worksites-fy2026-q4", "DOL OFLC LCA Worksite Data FY2026 Q4",
     "Worksite-level file for Labor Condition Applications (H-1B, H-1B1 and E-3), FY2026 Q4, listing each place of employment with wage and location.",
     "https://www.dol.gov/media/LCA_Worksites_FY2026_Q4.xlsx", "office-of-foreign-labor-certification-oflc-case-disclosure-data",
     "Worksite locations of sponsored H-1B roles; lets job-seeker products map sponsoring employers by state and city."),
    ("dol-oflc-perm-disclosure-data", "DOL OFLC PERM Disclosure Data FY2026 Q4",
     "Case-level disclosure file of Permanent Labor Certification (PERM) applications with employer, job, wage and decision.",
     "https://www.dol.gov/media/PERM_Disclosure_Data_FY2026_Q4.xlsx", "permanent-employment-certification-perm-program-historical-data",
     "Green-card sponsorship by employer; complements LCA data for job-seeker and employer-lead products."),
    ("dol-oflc-prevailing-wage-disclosure-data", "DOL OFLC Prevailing Wage Disclosure Data FY2026 Q4",
     "Disclosure file of prevailing wage determinations issued by OFLC, with occupation, location and wage.",
     "https://www.dol.gov/media/PW_Disclosure_Data_FY2026_Q4.xlsx", "prevailing-wage-program-historical-data",
     "Prevailing wages by occupation and area; wage context for job listings."),
    ("dol-oflc-h-2a-disclosure-data", "DOL OFLC H-2A Disclosure Data FY2026 Q4",
     "Case-level disclosure file of H-2A temporary agricultural labor certification applications.",
     "https://www.dol.gov/media/H-2A_Disclosure_Data_FY2026_Q4.xlsx", "h-2a-program-historical-data",
     "Agricultural employer demand for temporary workers; useful for seasonal job listings and employer leads."),
    ("dol-oflc-h-2b-disclosure-data", "DOL OFLC H-2B Disclosure Data FY2026 Q4",
     "Case-level disclosure file of H-2B temporary non-agricultural labor certification applications.",
     "https://www.dol.gov/media/H-2B_Disclosure_Data_FY2026_Q4.xlsx", "h-2b-program-historical-data",
     "Seasonal non-agricultural employer demand; useful for job listings and employer leads."),
    ("dol-oflc-cw-1-disclosure-data", "DOL OFLC CW-1 Disclosure Data FY2026 Q4",
     "Disclosure file of CW-1 transitional worker applications for the Commonwealth of the Northern Mariana Islands.",
     "https://www.dol.gov/sites/dolgov/files/ETA/oflc/pdfs/FY26Q4/CW-1_Disclosure_Data_FY2026_Q4.xlsx", "cw-1-program-historical-data",
     "Completes the OFLC disclosure family alongside LCA, PERM, H-2A and H-2B."),
]


def seed_entries(pool):
    out = []
    for sid, title, desc, dl, dg_slug, fit in SEEDS:
        x = pool.get(dg_slug) or {}
        dc = x.get("dcat") or {}
        per = dc.get("accrualPeriodicity")
        out.append({
            "id": sid, "title": title, "agency": DOL_AGENCY,
            "category": "labor-immigration", "description": desc, "landing_url": DOL_LANDING, "download_or_api_url": dl,
            "formats": ["XLSX"], "access": "bulk", "license": dc.get("license") or None,
            "update_cadence": PERIODICITY.get(per, per or None),
            "data_gov_id": dc.get("identifier") or None, "data_gov_slug": dg_slug if x else None,
            "fit_notes": fit, "_score": 10, "_pop": 0, "_org": "dol",
        })
    return out


def verify(s, entries, workers=16):
    urls = set()
    for e in entries:
        urls.add(e["landing_url"])
        if e.get("download_or_api_url"):
            urls.add(e["download_or_api_url"])
    results = {}
    with cf.ThreadPoolExecutor(workers) as ex:
        futs = {ex.submit(check_url, s, u): u for u in urls}
        done = 0
        for f in cf.as_completed(futs):
            u = futs[f]
            try:
                results[u] = f.result()
            except Exception:
                results[u] = "conn-error"
            done += 1
            if done % 200 == 0:
                print("checked %d/%d" % (done, len(urls)), file=sys.stderr)
    # inventory.data.gov answers 202 to every request while it is busy with parallel
    # checks, which hides real 404s. Re-check that host one request at a time.
    recheck = sorted(u for u in urls if urlparse(u).netloc == "inventory.data.gov")
    for u in recheck:
        time.sleep(1)
        results[u] = check_url(s, u)
    if recheck:
        print("re-checked %d inventory.data.gov URLs sequentially" % len(recheck), file=sys.stderr)
    ts = now_ct()
    for e in entries:
        ls = results[e["landing_url"]]
        ds = results[e["download_or_api_url"]] if e.get("download_or_api_url") else None
        e["_landing_status"] = ls
        e["_download_status"] = ds
        e["verified_at"] = ts
        e["http_status"] = {"landing_url": ls, "download_or_api_url": ds}
    return entries


def entry_passes(e):
    if not status_ok(e["_landing_status"]):
        return False
    if e.get("download_or_api_url") and not status_ok(e["_download_status"]):
        return False
    return True


CATEGORY_QUOTA = {
    "labor-employment": 25, "labor-immigration": 10, "business-securities": 20, "business-economy": 25,
    "census-demographics": 30, "health": 50, "transportation": 35, "energy": 15, "environment": 45,
    "agriculture-food": 30, "education": 30, "economy-finance": 35, "housing": 20, "science-patents": 25,
    "safety": 15, "government-spending": 10, "geospatial": 30, "justice-safety": 20, "other": 10,
}
AGENCY_CAP = 45


def agency_key(e):
    a = (e.get("agency") or "").lower()
    a = re.sub(r"^u\.s\. |, department of .*|department of the |department of |u\.s\. department of ", "", a)
    return a.strip()


def select(seeds, cands, target=TARGET):
    chosen, ids = [], set()
    for e in seeds:
        if entry_passes(e):
            chosen.append(e)
            ids.add(e["id"])
        else:
            print("seed dropped:", e["id"], e["http_status"], file=sys.stderr)
    seed_dg = {e["data_gov_slug"] for e in seeds}
    seed_titles = {norm_series(e["title"]) for e in seeds}
    # data.gov records that duplicate the OFLC disclosure family
    oflc = re.compile(r"oflc|foreign labor certification|\(lca\)|\(perm\)|h-2a program|h-2b program|cw-1 program|prevailing wage program", re.I)
    ok = [c for c in cands if entry_passes(c) and c["data_gov_slug"] not in seed_dg and c["id"] not in ids
          and norm_series(c["title"]) not in seed_titles and not (c["_org"] == "dol" and oflc.search(c["title"]))]

    def clean(c):
        return all(v is None or (isinstance(v, int) and 200 <= v < 400) for v in (c["_landing_status"], c["_download_status"]))

    # prefer entries with downloadable data and a clean 2xx/3xx check
    ok.sort(key=lambda c: (-c["_score"], -int(clean(c)), -(c["_pop"] or 0), c["title"].lower()))
    seen_titles, dedup = set(), []
    for c in ok:
        t = norm_series(c["title"])
        if t in seen_titles:
            continue
        seen_titles.add(t)
        dedup.append(c)
    ok = dedup
    agency_count = Counter(agency_key(e) for e in chosen)
    by_cat = defaultdict(list)
    for c in ok:
        by_cat[c["category"]].append(c)
    cat_count = Counter(e["category"] for e in chosen)

    def take(c):
        chosen.append(c)
        ids.add(c["id"])
        agency_count[agency_key(c)] += 1
        cat_count[c["category"]] += 1

    # pass 1: fill category quotas, round-robin across agencies inside each category
    for cat, quota in CATEGORY_QUOTA.items():
        lst = by_cat.get(cat, [])
        while cat_count[cat] < quota and lst and len(chosen) < target:
            progressed = False
            seen = set()
            for c in list(lst):
                if cat_count[cat] >= quota or len(chosen) >= target:
                    break
                ak = agency_key(c)
                if c["id"] in ids or ak in seen or agency_count[ak] >= AGENCY_CAP:
                    continue
                seen.add(ak)
                lst.remove(c)
                take(c)
                progressed = True
            if not progressed:
                for c in list(lst):
                    if cat_count[cat] >= quota or len(chosen) >= target:
                        break
                    if c["id"] in ids or agency_count[agency_key(c)] >= AGENCY_CAP:
                        continue
                    lst.remove(c)
                    take(c)
                    progressed = True
                if not progressed:
                    break
    # pass 2: top up to the target, respecting the agency cap first
    rest = [c for c in ok if c["id"] not in ids]
    for respect_cap in (True, False):
        for c in rest:
            if len(chosen) >= target:
                break
            if c["id"] in ids:
                continue
            if respect_cap and agency_count[agency_key(c)] >= AGENCY_CAP:
                continue
            take(c)
    return chosen


FIELDS = ["id", "title", "agency", "category", "description", "landing_url", "download_or_api_url", "formats", "access",
          "license", "update_cadence", "data_gov_id", "data_gov_slug", "fit_notes", "verified_at", "http_status"]


def md_escape(s):
    return (s or "").replace("|", "\\|").replace("[", "\\[").replace("]", "\\]")


def write_outputs(chosen, stats):
    os.makedirs(os.path.dirname(OUT_JSON), exist_ok=True)
    entries = [{k: e.get(k) for k in FIELDS} for e in chosen]
    doc = {
        "title": "US government open datasets catalog",
        "description": "Catalog of 500 distinct US federal government datasets with official landing pages and download or API links, each checked over HTTP.",
        "generated_at": stats["generated_at"],
        "generator": "scripts/build-us-gov-catalog.py",
        "sources": [
            "https://catalog.data.gov/search (data.gov catalog search; federal organizations only)",
            "https://www.dol.gov/agencies/eta/foreign-labor/performance (DOL OFLC disclosure data)",
        ],
        "verification": {
            "method": "HTTP HEAD, falling back to a ranged GET (first 2 KB), following redirects, browser User-Agent.",
            "keep_rule": "An entry is dropped when its landing or download URL returns 404/410 or fails DNS. 401/403/429/5xx/timeouts are kept and recorded because many .gov hosts filter automated clients.",
            "stats": stats["verification"],
        },
        "counts": {"total": len(entries), "by_category": stats["by_category"], "by_agency": stats["by_agency"]},
        "datasets": entries,
    }
    with open(OUT_JSON, "w") as f:
        json.dump(doc, f, indent=1, ensure_ascii=False)
        f.write("\n")
    L = []
    L.append("# US government open datasets")
    L.append("")
    L.append("A catalog of **%d distinct US federal government datasets**, machine-readable in [data/sources/us-government-datasets.json](../data/sources/us-government-datasets.json)." % len(entries))
    L.append("")
    L.append("## How it was built")
    L.append("")
    L.append("- The catalog starts with the US Department of Labor OFLC disclosure files linked from the official [OFLC performance data page](https://www.dol.gov/agencies/eta/foreign-labor/performance): LCA Disclosure Data (H-1B, H-1B1, E-3) for FY2026 Q1, Q2, Q3 and Q4, LCA Worksite Data FY2026 Q4, then PERM, Prevailing Wage, H-2A, H-2B and CW-1 disclosure data for FY2026 Q4.")
    L.append("- The other entries come from the data.gov catalog search (https://catalog.data.gov/search, which returns JSON; the legacy CKAN /api/3/action/package_search endpoint answers 404). Only records published by organizations typed *Federal Government* are kept.")
    L.append("- One entry per dataset series: titles that differ only by year, quarter or version are collapsed, and the many TIGER/Line shapefile records are capped at two entries.")
    L.append("- Records whose titles indicate documentation rather than data (guidelines, templates, manuals, brochures) are skipped.")
    L.append("- Every landing_url and download_or_api_url was checked over HTTP (HEAD, then a ranged GET, following redirects). Entries with a 404, 410 or DNS failure were dropped. Hosts that answer 403/429 or time out for automated clients are kept, with the status recorded in http_status.")
    L.append("- inventory.data.gov answers 202 to every request while it is busy with parallel checks, which can hide a 404, so URLs on that host are re-checked one at a time after the parallel pass.")
    L.append("- Metadata (description, license, update cadence, formats) is copied from the catalog record or the agency page. Unknown values are null; nothing is estimated.")
    L.append("")
    v = stats["verification"]
    L.append("Verified at: %s (America/Chicago). URL checks: %d URLs checked across %d candidate entries; %d candidate entries passed; %d dropped." % (
        stats["generated_at"], v["urls_checked"], v["candidate_entries_checked"], v["entries_passed"], v["entries_dropped"]))
    L.append("")
    L.append("## Counts by category")
    L.append("")
    L.append("| Category | Datasets |")
    L.append("| :-- | --: |")
    for k, n in stats["by_category"].items():
        L.append("| %s | %d |" % (k, n))
    L.append("")
    L.append("## Counts by agency")
    L.append("")
    L.append("| Agency | Datasets |")
    L.append("| :-- | --: |")
    for k, n in stats["by_agency"].items():
        L.append("| %s | %d |" % (k, n))
    L.append("")
    L.append("## Regenerate")
    L.append("")
    L.append("Run from the repository root. Python 3.9+ and curl are required (curl is the fallback for hosts that reject Python's TLS fingerprint, such as dol.gov).")
    L.append("")
    L.append("~~~sh")
    L.append("python3 -m pip install requests")
    L.append("python3 scripts/build-us-gov-catalog.py               # harvest data.gov, check every URL, write both outputs")
    L.append("python3 scripts/build-us-gov-catalog.py --reuse-pool  # reuse the cached harvest, re-check every URL")
    L.append("python3 scripts/build-us-gov-catalog.py --offline     # rebuild both outputs from the cached verified pool, no network")
    L.append("~~~")
    L.append("")
    L.append("The cache lives in .cache/us-gov-catalog/ (pool.json is the harvest, verified.json the checked candidates, stats.json the summary) and is not committed. A fresh harvest can return slightly different data.gov records, and URL statuses can change between runs, so the selection can differ; --offline reproduces the same selection from the same cached verified pool.")
    L.append("")
    L.append("## Datasets")
    by_cat = defaultdict(list)
    for i, e in enumerate(entries):
        by_cat[e["category"]].append((i + 1, e))
    order = [c for c in stats["by_category"] if c in by_cat]
    if "labor-immigration" in order:
        order.remove("labor-immigration")
        order.insert(0, "labor-immigration")
    for cat in order:
        L.append("")
        L.append("### " + cat)
        L.append("")
        L.append("| # | Dataset | Agency | Access | Formats | Cadence | HTTP |")
        L.append("| --: | :-- | :-- | :-- | :-- | :-- | :-- |")
        for n, e in by_cat[cat]:
            link = "[%s](%s)" % (md_escape(e["title"]), e["landing_url"])
            if e.get("download_or_api_url"):
                link += " ([data](%s))" % e["download_or_api_url"]
            hs = e["http_status"]
            st = str(hs["landing_url"]) + ("/%s" % hs["download_or_api_url"] if e.get("download_or_api_url") else "")
            L.append("| %d | %s | %s | %s | %s | %s | %s |" % (n, link, md_escape(e["agency"]), e["access"] or "", ", ".join(e["formats"] or []), e["update_cadence"] or "", st))
    L.append("")
    with open(OUT_MD, "w") as f:
        f.write("\n".join(L))


def summarize(chosen, verified_seeds, verified_cands):
    allv = verified_seeds + verified_cands
    urls = set()
    for e in allv:
        urls.add(e["landing_url"])
        if e.get("download_or_api_url"):
            urls.add(e["download_or_api_url"])
    st = Counter()
    for e in chosen:
        for k in ("landing_url", "download_or_api_url"):
            val = e["http_status"].get(k)
            if val is not None:
                st[str(val)] += 1
    return {
        "urls_checked": len(urls),
        "candidate_entries_checked": len(allv),
        "entries_passed": sum(1 for e in allv if entry_passes(e)),
        "entries_dropped": sum(1 for e in allv if not entry_passes(e)),
        "selected_url_status_counts": dict(sorted(st.items())),
        "selected_entries_with_non_2xx_3xx_status": sum(
            1 for e in chosen if any(v is not None and not (isinstance(v, int) and 200 <= v < 400) for v in e["http_status"].values())
        ),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--offline", action="store_true", help="reuse cached verified pool")
    ap.add_argument("--reuse-pool", action="store_true", help="reuse cached harvest pool, re-verify URLs")
    args = ap.parse_args()
    os.makedirs(CACHE, exist_ok=True)
    s = session()
    vpath = os.path.join(CACHE, "verified.json")
    if args.offline and os.path.exists(vpath):
        cached = json.load(open(vpath))
        seeds, cands = cached["seeds"], cached["cands"]
    else:
        ppath = os.path.join(CACHE, "pool.json")
        if args.reuse_pool and os.path.exists(ppath):
            p = json.load(open(ppath))
            pool, hints = p["pool"], p["hints"]
        else:
            pool, hints = harvest(s)
        seeds = seed_entries(pool)
        cands = build_candidates(pool, hints)
        print("candidates after filters: %d" % len(cands), file=sys.stderr)
        verify(s, seeds + cands)
        json.dump({"seeds": seeds, "cands": cands}, open(vpath, "w"))
    chosen = select(seeds, cands)
    if len(chosen) != TARGET:
        print("WARNING: only %d entries passed" % len(chosen), file=sys.stderr)
    stats = {
        "generated_at": chosen[0]["verified_at"] if chosen else now_ct(),
        "by_category": dict(Counter(e["category"] for e in chosen).most_common()),
        "by_agency": dict(Counter(e["agency"] for e in chosen).most_common()),
        "verification": summarize(chosen, seeds, cands),
    }
    write_outputs(chosen, stats)
    with open(os.path.join(CACHE, "stats.json"), "w") as f:
        json.dump(stats, f, indent=1)
    print(json.dumps(stats, indent=1))


if __name__ == "__main__":
    main()
