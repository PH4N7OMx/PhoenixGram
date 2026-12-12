"""Port of Telegram Desktop's emoji codegen (codegen/emoji/data_read.cpp, data.cpp).

Reads lib_ui/emoji.txt and reproduces the generated emoji list order, which is the
tile order of Resources/emoji/emoji_N.webp (32 columns x 16 rows of 72 px per sprite).
Writes assets/emoji/emoji.txt in a compact format read by src/emoji.rs:

    E <hex codepoints of the display id> <flags>   one line per list entry, in order
    A <hex codepoints of an alias> <index>         extra lookup keys
    C <name> <base indices>                        picker categories

Flags: `p` postfixed (append U+FE0F when inserting), `v` has five skin-tone variants
following it, `r` the emoji only counts when followed by U+FE0F.
"""

from __future__ import annotations

import re
from pathlib import Path

POSTFIX = 0xFE0F
JOINER = 0x200D
COLORS = [0x1F3FB, 0x1F3FC, 0x1F3FD, 0x1F3FE, 0x1F3FF]
COLOR_MASK = COLORS[0]
POSTFIX_REQUIRED = [[0x2122, POSTFIX], [0xA9, POSTFIX], [0xAE, POSTFIX]]
FLAG_ALIASES = [([0x1F1E8, 0x1F1F5], [0x1F1EB, 0x1F1F7])]
CATEGORY_NAMES = ["people", "nature", "food", "activity", "travel", "objects", "symbols"]
IMAGES_PER_ROW = 32
ROWS_PER_SPRITE = 16


def bare(ids: list[int]) -> tuple[int, ...]:
    return tuple(c for c in ids if c != POSTFIX)


def read_file(text: str) -> list[list[list[list[str]]]]:
    text = text.replace("\r\n", "\n")
    sections = []
    for section_text in re.split(r"-{8,}|={8,}", text):
        parts = []
        for part_text in section_text.split("\n\n"):
            lines = []
            for line_text in part_text.split("\n"):
                strings = []
                for piece in line_text.split(","):
                    start = piece.find('"')
                    if start < 0:
                        continue
                    end = piece.find('"', start + 1)
                    if end < 0 or piece.find('"', end + 1) >= 0:
                        raise ValueError(f"bad emoji entry: {piece!r}")
                    if end > start + 1:
                        strings.append(piece[start + 1 : end])
                if strings:
                    lines.append(strings)
            if lines:
                parts.append(lines)
        if parts:
            sections.append(parts)
    return sections


def codes(s: str) -> list[int]:
    return [ord(c) for c in s]


def find_colored_line(file, colored: str) -> list[str]:
    for part in file[0]:
        for line in part:
            if line[0] == colored:
                return line
    raise ValueError(f"colored emoji not found: {colored}")


def read_data(path: Path):
    file = read_file(path.read_text(encoding="utf-8"))
    if len(file) < 3 or len(file[0]) != 8 or len(file[1]) > 8:
        raise ValueError("wrong emoji.txt layout")
    colored = []
    for line in file[2][0]:
        for s in line:
            found = find_colored_line(file, s)
            if len(found) != 6:
                raise ValueError(f"wrong simple colored emoji: {s}")
            colored.append(codes(found[1]))
    double_colored = []
    if len(file[2]) > 1:
        for line in file[2][1]:
            for s in line:
                found = find_colored_line(file, s)
                if len(found) != 26:
                    raise ValueError(f"wrong double colored emoji: {s}")
                double_colored.append((codes(found[0]), codes(found[1]), codes(found[2])))
    categories: list[list[list[int]]] = [[] for _ in CATEGORY_NAMES]
    index = 0
    used = 0
    for section in file[0]:
        first = section[0][0]
        replaced = next((s for s in file[1] if s[0][0] == first), None)
        if replaced is not None:
            used += 1
        for line in replaced if replaced is not None else section:
            for s in line:
                categories[index].append(codes(s))
        if index + 1 < len(categories):
            index += 1
    if used != len(file[1]):
        raise ValueError("unused non-colored section replacements")
    other = []
    if len(file) > 3:
        for section in file[3]:
            for line in section:
                other.extend(codes(s) for s in line)
    return colored, double_colored, categories, other


def generate(emoji_txt: Path):
    colored, double_colored, categories, other = read_data(emoji_txt)
    aliases: dict[tuple, list[tuple]] = {}

    def add_alias(original: tuple, aliased: tuple) -> None:
        entries = aliases.setdefault(original, [])
        if aliased not in entries:
            entries.append(aliased)

    variated = set()
    for row in colored:
        if row[1] != COLOR_MASK:
            raise ValueError("color code should appear at index 1")
        variated.add(tuple(c for i, c in enumerate(row) if i != 1 and c != POSTFIX))

    double_variated: dict[tuple, tuple[list[int], list[int]]] = {}
    for original, same, different in double_colored:
        if same.count(COLOR_MASK) == 1:
            for color in COLORS:
                copy = list(same)
                copy[1] = color
                same_with_color = bare(copy)
                copy = [color if c in (COLORS[0], COLORS[1]) else c for c in different]
                add_alias(same_with_color, bare(copy))
        elif len(original) == 1:
            for color in COLORS:
                same_with_color = bare([color if c == COLOR_MASK else c for c in same])
                add_alias(bare(original + [color]), same_with_color)
        template = [original[0], COLOR_MASK] if len(original) == 1 else same
        double_variated[bare(original)] = (template, different)

    for inp, real in FLAG_ALIASES:
        add_alias(bare(real), bare(inp))

    postfix_required_ids = {bare(row) for row in POSTFIX_REQUIRED}
    entries: list[dict] = []
    lookup: dict[tuple, int] = {}
    added_aliases = set()

    def add_one(bare_id: tuple, emoji: dict) -> int:
        existing = lookup.get(bare_id)
        if existing is not None:
            if entries[existing]["postfixed"] != emoji["postfixed"]:
                raise ValueError("same emoji found with different postfixed property")
            return existing
        index = len(entries)
        lookup[bare_id] = index
        emoji["required"] = bare_id in postfix_required_ids
        entries.append(emoji)
        if bare_id in aliases:
            added_aliases.add(bare_id)
            for alias in aliases[bare_id]:
                if alias in lookup:
                    raise ValueError("emoji alias already in the map")
                lookup[alias] = index
        return index

    category_indices: list[list[int]] = []

    def append_category(category: list[list[int]]) -> list[int]:
        result = []
        for ident in category:
            bare_id = bare(ident)
            start, end = 0, len(ident)
            postfixed = end - start == 2 and ident[end - 1] == POSTFIX
            if postfixed:
                end -= 1
            if any(c in COLORS for c in ident[start:end]):
                raise ValueError("color code found in a category emoji")
            emoji = {"id": ident[start:end], "postfixed": postfixed, "variated": False}
            index = add_one(bare_id, emoji)
            if bare_id in variated:
                entries[index]["variated"] = True
                base = [ident[start]]
                start += 1
                if ident[start:end].count(POSTFIX) == 2 and ident[start] == POSTFIX:
                    start += 1
                for color in COLORS:
                    tail = ident[start:end]
                    colored_id = base + [color] + tail
                    bare_colored = tuple(base + [color] + [c for c in tail if c != POSTFIX])
                    add_one(
                        bare_colored,
                        {"id": colored_id, "postfixed": False, "variated": False},
                    )
            elif bare_id in double_variated:
                same, different = double_variated[bare_id]
                for color1 in COLORS:
                    for color2 in COLORS:
                        pattern = same if color1 == color2 else different
                        ident2 = [
                            color1 if c == COLORS[0] else color2 if c == COLORS[1] else c
                            for c in pattern
                            if c != POSTFIX
                        ]
                        add_one(
                            tuple(ident2),
                            {
                                "id": ident2,
                                "postfixed": pattern[-1] == POSTFIX,
                                "variated": False,
                            },
                        )
            result.append(index)
        return result

    for category in categories:
        category_indices.append(append_category(category))
    append_category(other)
    if added_aliases != set(aliases):
        raise ValueError("not all emoji aliases were added")

    per_sprite = IMAGES_PER_ROW * ROWS_PER_SPRITE
    return entries, lookup, category_indices, per_sprite


def write(emoji_txt: Path, out: Path) -> tuple[int, int]:
    entries, lookup, categories, per_sprite = generate(emoji_txt)
    lines = []
    for entry in entries:
        flags = ("p" if entry["postfixed"] else "") + ("v" if entry["variated"] else "") + (
            "r" if entry["required"] else ""
        )
        hexes = "-".join(f"{c:x}" for c in entry["id"])
        lines.append(f"E {hexes} {flags or '-'}")
    primary = {
        tuple(c for c in entry["id"] if c != POSTFIX): i for i, entry in enumerate(entries)
    }
    for key, index in sorted(lookup.items(), key=lambda item: item[1]):
        if primary.get(key) != index:
            lines.append(f"A {'-'.join(f'{c:x}' for c in key)} {index}")
    for name, indices in zip(CATEGORY_NAMES, categories):
        lines.append(f"C {name} {' '.join(map(str, indices))}")
    out.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    sprites = (len(entries) + per_sprite - 1) // per_sprite
    return len(entries), sprites


def write_shortcodes(autocomplete_json: Path, out: Path) -> int:
    """Legacy `:shortcode` suggestions (lib_ui/emoji_suggestions/emoji_autocomplete.json).

    Writes `S <hex codepoints> <code> [<alias>...]` lines without the colons.
    """
    import json

    data = json.loads(autocomplete_json.read_text(encoding="utf-8"))
    lines = []
    for entry in data.values():
        codes = [entry["alpha_code"]] + [a for a in entry["aliases"].split("|") if a]
        codes = [c.strip(":").lower() for c in codes if c.startswith(":") and c.endswith(":")]
        if not codes:
            continue
        lines.append(f"S {entry['output']} {' '.join(codes)}")
    lines.sort()
    out.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    return len(lines)
