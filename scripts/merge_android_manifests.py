#!/usr/bin/env python3
"""Merge the AAR manifests vendored for the Play services identity API.

The native Android build has no Gradle and therefore no manifest merger.  This
script is the small, deterministic subset the vendored AARs need:

* keep the app manifest's root attributes, order and application element;
* append each library's ``<uses-permission>`` entries, de-duplicated;
* append each library's ``<application>`` children (activities, services,
  meta-data), de-duplicated by tag and ``android:name`` so a library cannot
  replace an app entry;
* resolve ``@integer/<name>`` values from the library's own
  ``res/values/values.xml``.  The only such reference in this set is
  ``com.google.android.gms.version`` -> ``google_play_services_version``, and
  aapt2 needs a literal because the AAR resources are not linked into the
  Muninn resource table.

Unlike a Gradle manifest merger this one is deliberately fail-fast rather than
best-effort: anything it cannot carry through exactly (an unknown element, an
attribute outside the ``android`` namespace, a resource reference other than
``@integer/...`` or an ``@android:`` framework reference, or a duplicate whose
attributes disagree) aborts the build naming the file and the offending item.
Silently dropping a manifest entry is how a library loses a permission or a
component at packaging time.  ``vendor/aar/README.md`` records the supported
subset.

Usage:
    merge_android_manifests.py --app OUT/AndroidManifest.xml \
        --aar OUT/aar/play-services-base-18.3.0 ... --out OUT/merged.xml
"""

from __future__ import annotations

import argparse
import sys
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import NoReturn

ANDROID = "http://schemas.android.com/apk/res/android"
ANDROID_ATTRIBUTE = f"{{{ANDROID}}}"
ET.register_namespace("android", ANDROID)

# The supported subset, verified against the four pinned AARs
# (vendor/aar/README.md documents it and the hashes of the exact bytes).
PERMISSION_TAGS = {"uses-permission", "uses-permission-sdk-23"}
USES_SDK_ATTRIBUTES = {"minSdkVersion"}
PERMISSION_ATTRIBUTES = {"name"}
APPLICATION_CHILD_ATTRIBUTES = {
    "activity": {"name", "excludeFromRecents", "exported", "theme"},
    "service": {"name", "exported", "permission", "visibleToInstantApps"},
    "meta-data": {"name", "value"},
}


def android(name: str) -> str:
    return f"{{{ANDROID}}}{name}"


NAMESPACE_LABELS = {
    ANDROID: "android",
    "http://schemas.android.com/tools": "tools",
}


def display_attribute(key: str) -> str:
    """``{android}name`` -> ``android:name`` for error messages."""
    if key.startswith("{"):
        namespace, _, local = key[1:].partition("}")
        return f"{NAMESPACE_LABELS.get(namespace, namespace)}:{local}"
    return key


def reject(source: Path, message: str) -> NoReturn:
    raise SystemExit(f"{source}: {message}")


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


def validate_root(root: ET.Element, source: Path) -> None:
    """The library manifest root contributes no attributes to the merge."""
    if root.tag != "manifest":
        reject(source, f"root element is <{root.tag}>, expected <manifest>")
    for key in root.attrib:
        if key.startswith("{"):
            reject(
                source,
                f"root attribute {display_attribute(key)} is namespaced; the merger "
                "only understands <manifest package=\"...\">",
            )


def validate_reference(value: str, tag: str, attribute: str, source: Path) -> None:
    if value.startswith(("@integer/", "@android:")) or not value.startswith(("@", "?")):
        return
    reject(
        source,
        f'<{tag} {attribute}="{value}"> is a resource reference the merger cannot '
        "resolve; supported references are @integer/<name> and @android:<framework>",
    )


def validate_element(
    element: ET.Element, allowed_attributes: set[str], source: Path
) -> None:
    if element.tag.startswith("{"):
        reject(
            source,
            f"element <{element.tag}> is namespaced; the merger only understands "
            "unqualified manifest element names",
        )
    for key, value in element.attrib.items():
        if not key.startswith(ANDROID_ATTRIBUTE):
            reject(
                source,
                f"<{element.tag}> attribute {display_attribute(key)} is outside the "
                "android namespace",
            )
        if key[len(ANDROID_ATTRIBUTE) :] not in allowed_attributes:
            reject(
                source,
                f"<{element.tag}> has unsupported attribute {display_attribute(key)}; "
                "extend merge_android_manifests.py and vendor/aar/README.md together",
            )
        validate_reference(value, element.tag, display_attribute(key), source)


def validate_application(application: ET.Element, source: Path) -> None:
    if application.attrib:
        attributes = ", ".join(display_attribute(key) for key in application.attrib)
        reject(
            source,
            f"library <application> attributes ({attributes}) are not merged; the "
            "app's own <application> wins",
        )
    for item in application:
        if item.tag not in APPLICATION_CHILD_ATTRIBUTES:
            reject(
                source,
                f"<application> child <{item.tag}> is outside the merger's supported "
                f"subset ({', '.join(sorted(APPLICATION_CHILD_ATTRIBUTES))})",
            )
        validate_element(item, APPLICATION_CHILD_ATTRIBUTES[item.tag], source)


def add_unique(
    entries: dict[tuple[str, str], tuple[ET.Element, Path]],
    element: ET.Element,
    source: Path,
) -> bool:
    """Record ``element``; fail if a same-named entry has different attributes."""
    key = element_key(element)
    existing = entries.get(key)
    if existing is None:
        entries[key] = (element, source)
        return True
    previous, previous_source = existing
    if previous.attrib != element.attrib:
        reject(
            source,
            f"<{element.tag} android:name=\"{key[1]}\"> duplicates the entry from "
            f"{previous_source} but its attributes differ; refusing to drop them",
        )
    return False


def merge(app_path: Path, aar_dirs: list[Path], out_path: Path) -> None:
    app = parse_manifest(app_path)
    application = app.find("application")
    if application is None:
        raise SystemExit(f"{app_path} has no <application> element")

    integers: dict[str, str] = {}
    for aar in aar_dirs:
        for name, value in library_integers(aar).items():
            integers.setdefault(name, value)

    permissions: dict[tuple[str, str], tuple[ET.Element, Path]] = {
        element_key(item): (item, app_path)
        for item in app
        if item.tag in PERMISSION_TAGS
    }
    children: dict[tuple[str, str], tuple[ET.Element, Path]] = {
        element_key(item): (item, app_path) for item in application
    }
    app_top_level = [item for item in app if item.tag != "application"]
    app_application_children = list(application)
    library_children: list[ET.Element] = []

    for aar in aar_dirs:
        manifest_path = aar / "AndroidManifest.xml"
        manifest = parse_manifest(manifest_path)
        validate_root(manifest, manifest_path)
        for item in manifest:
            if item.tag == "uses-sdk":
                # The app manifest owns minSdkVersion/targetSdkVersion; the AAR
                # value is only validated so an unexpected attribute fails fast.
                validate_element(item, USES_SDK_ATTRIBUTES, manifest_path)
                continue
            if item.tag in PERMISSION_TAGS:
                validate_element(item, PERMISSION_ATTRIBUTES, manifest_path)
                resolve_element(item, integers, manifest_path)
                if add_unique(permissions, item, manifest_path):
                    app_top_level.append(item)
                continue
            if item.tag == "application":
                validate_application(item, manifest_path)
                for child in item:
                    resolve_element(child, integers, manifest_path)
                    key = element_key(child)
                    if not key[1]:
                        reject(
                            manifest_path,
                            f"has <{child.tag}> without android:name",
                        )
                    if add_unique(children, child, manifest_path):
                        library_children.append(child)
                continue
            reject(
                manifest_path,
                f"top-level <{item.tag}> is outside the merger's supported subset "
                f"({', '.join(sorted(PERMISSION_TAGS | {'uses-sdk', 'application'}))})",
            )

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
