#!/usr/bin/env python3
"""Merge the AAR manifests vendored for the Play services identity API.

The native Android build has no Gradle and therefore no manifest merger.  This
script is the small, deterministic subset the vendored AARs need:

* keep the app manifest's root attributes, order and application element;
* append each library's ``<uses-permission>`` entries, de-duplicated;
* append each library's ``<application>`` children (activities, services,
  providers, meta-data), de-duplicated by tag and ``android:name`` so a
  library cannot replace an app entry;
* resolve ``@integer/<name>`` values from the library's own
  ``res/values/values.xml``.  The only such reference in this set is
  ``com.google.android.gms.version`` -> ``google_play_services_version``, and
  aapt2 needs a literal because the AAR resources are not linked into the
  Muninn resource table.

Usage:
    merge_android_manifests.py --app OUT/AndroidManifest.xml \
        --aar OUT/aar/play-services-base-18.3.0 ... --out OUT/merged.xml
"""

from __future__ import annotations

import argparse
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ANDROID = "http://schemas.android.com/apk/res/android"
ET.register_namespace("android", ANDROID)


def android(name: str) -> str:
    return f"{{{ANDROID}}}{name}"


def parse_manifest(path: Path) -> ET.Element:
    try:
        return ET.parse(path).getroot()
    except ET.ParseError as error:
        raise SystemExit(f"could not parse {path}: {error}") from error


def library_integers(aar: Path) -> dict[str, str]:
    """Integer values a library defines, for resolving ``@integer/name``."""
    values = aar / "res" / "values" / "values.xml"
    if not values.is_file():
        return {}
    root = parse_manifest(values)
    return {
        element.attrib["name"]: (element.text or "").strip()
        for element in root.findall("integer")
        if "name" in element.attrib
    }


def resolve_value(value: str, integers: dict[str, str], source: Path) -> str:
    if not value.startswith("@integer/"):
        return value
    name = value[len("@integer/") :]
    try:
        return integers[name]
    except KeyError:
        raise SystemExit(
            f"{source} references @integer/{name}, which no vendored AAR defines"
        ) from None


def resolve_element(element: ET.Element, integers: dict[str, str], source: Path) -> None:
    for key, value in list(element.attrib.items()):
        element.set(key, resolve_value(value, integers, source))
    for child in element:
        resolve_element(child, integers, source)


def element_key(element: ET.Element) -> tuple[str, str]:
    return (element.tag, element.get(android("name"), ""))


def merge(app_path: Path, aar_dirs: list[Path], out_path: Path) -> None:
    app = parse_manifest(app_path)
    application = app.find("application")
    if application is None:
        raise SystemExit(f"{app_path} has no <application> element")

    integers: dict[str, str] = {}
    for aar in aar_dirs:
        for name, value in library_integers(aar).items():
            integers.setdefault(name, value)

    permissions = {
        element_key(item)
        for item in app
        if item.tag in {"uses-permission", "uses-permission-sdk-23"}
    }
    children = {element_key(item) for item in application}
    app_top_level = [item for item in app if item.tag != "application"]
    app_application_children = list(application)
    library_children: list[ET.Element] = []

    for aar in aar_dirs:
        manifest = parse_manifest(aar / "AndroidManifest.xml")
        for item in manifest:
            if item.tag in {"uses-permission", "uses-permission-sdk-23"}:
                key = element_key(item)
                if key not in permissions:
                    permissions.add(key)
                    app_top_level.append(item)
        library_application = manifest.find("application")
        if library_application is None:
            continue
        for item in library_application:
            key = element_key(item)
            if not key[1]:
                raise SystemExit(
                    f"{aar / 'AndroidManifest.xml'} has <{item.tag}> without android:name"
                )
            if key in children:
                continue
            resolve_element(item, integers, aar / "AndroidManifest.xml")
            children.add(key)
            library_children.append(item)

    root = ET.Element("manifest", app.attrib)
    for item in app_top_level:
        root.append(item)
    application = ET.SubElement(root, "application", application.attrib)
    for item in app_application_children:
        application.append(item)
    for item in library_children:
        application.append(item)

    if hasattr(ET, "indent"):
        ET.indent(root, space="    ")
    out_path.parent.mkdir(parents=True, exist_ok=True)
    ET.ElementTree(root).write(out_path, encoding="utf-8", xml_declaration=True)
    out_path.write_bytes(out_path.read_bytes() + b"\n")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", required=True, type=Path)
    parser.add_argument("--aar", required=True, action="append", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args(argv)
    merge(args.app, args.aar, args.out)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
