# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright © Bruce Perens K6BP.
"""The glossary as a lookup, and the links from any page's text to it (hover/focus/tap definitions: static/src/js/glossary_tooltip.js).

`GlossaryIndex` says which glossary entry a word means (ignoring case, spacing, hyphens, a trailing "(ACRONYM)", plural or singular).
`GlossaryLinker.link(html)` finds the glossary words in any HTML and links the first mention of each in each page section:

* case-insensitive, whole words, longest term first ("solar flux index" before "solar flux"); a term of three letters or fewer
  ("AM", "Ap", "SSN") matches only as it is written in the glossary, or the verb "am" would link;
* a section starts at each h1 or h2; a term is linked once per section, later mentions stay plain text;
* never inside a heading, a link, code/pre/kbd/samp, script/style, a form control or its label, a button, an svg, an element with
  `data-no-glossary`, or glossary markup already there, and never in an attribute.

A link is `<a class="glossary-term glossary-link" href="/glossary#term-x" aria-describedby="ID">word</a>` followed by
`<span class="glossary-def" id="ID" hidden>definition</span>`. Plain Python, no Odoo import."""
import re
from html import escape, unescape

_TAG = re.compile(r"<[^>]+>")
_TRAILING_PAREN = re.compile(r"\s*\(([^()]*)\)\s*$")
_DASHES = re.compile(r"[‐-―-]+")
MAX_DEFINITION = 1200


# [@ANCHOR: knowledge:glossary_linker_term_slug]
def term_slug(name):
    slug = re.sub(r"[^a-z0-9]+", "-", unescape(name or "").lower()).strip("-")
    return slug or "term"


# [@ANCHOR: knowledge:glossary_linker_anchors]
def anchors(names):
    """{lower-case name: anchor id} for a list of glossary term names."""
    return {" ".join(name.split()).lower(): "term-" + term_slug(name) for name in names if name}


# [@ANCHOR: knowledge:glossary_linker_canonical]
def canonical(word):
    """A word reduced to the key it is looked up by: no tags or entities, lower case, one space between words, hyphens as
    spaces, curly quotes straight, a possessive 's dropped, a leading "the" dropped, no end punctuation."""
    text = unescape(_TAG.sub("", word or "")).replace("’", "'").replace("‘", "'").lower()
    text = _DASHES.sub(" ", text.replace("\\", ""))
    text = re.sub(r"\s*\([^)]*$", "", text)  # a parenthesis the author never closed: "standing wave ratio (swr"
    text = re.sub(r"'s\b", "", text)
    text = " ".join(text.split()).strip(" .,;:!?\"'")
    return re.sub(r"^(the|a|an) ", "", text)


# [@ANCHOR: knowledge:glossary_linker_paren_split]
def _paren_split(name):
    """(name without a trailing "(...)", the text inside it) or None."""
    found = _TRAILING_PAREN.search(name)
    return (name[:found.start()], found.group(1)) if found else None


# [@ANCHOR: knowledge:glossary_linker_variants]
def _variants(key):
    """Other forms of a key: the plural/singular of its last word."""
    out = []
    if key.endswith("ies") and len(key) > 4:
        out.append(key[:-3] + "y")
    if key.endswith("es") and len(key) > 3:
        out.append(key[:-2])
    if key.endswith("s") and not key.endswith("ss") and len(key) > 2:
        out.append(key[:-1])
    if key.endswith("y") and len(key) > 3:
        out.append(key[:-1] + "ies")
    out += [key + "s", key + "es"]
    return out


# [@ANCHOR: knowledge:glossary_linker_index]
class GlossaryIndex:
    """The glossary as the lesson renderer uses it. `rows` is [(name, definition, alias_for)] in priority order (the first row of a
    name wins). An alias row ("ICS" is an alias for "Incident Command System") answers with the definition of the term it names."""

    # [@ANCHOR: knowledge:glossary_linker_index_init]
    def __init__(self, rows):
        self.entries = {}  # canonical key -> (name, definition)
        self._weak = {}  # plural/singular/acronym keys, used only when no entry has the word's own key
        by_name = {}
        rows = [(" ".join((r[0] or "").split()), " ".join((r[1] or "").split()), " ".join((r[2] or "").split())) for r in rows]
        for name, definition, alias in rows:
            if name and definition:
                by_name.setdefault(canonical(name), (name, definition))
        for name, definition, alias in rows:
            if not name:
                continue
            target = by_name.get(canonical(alias)) if alias else None
            if target:
                definition = target[1]
            elif alias and definition.lower().startswith("see "):
                continue  # "See X." and X has no definition of its own: nothing to show
            if not definition:
                continue
            key = canonical(name)
            self.entries.setdefault(key, (name, definition))
            split = _paren_split(name)
            if split:  # "Incident Command System (ICS)": also known as "incident command system" and as "ics"
                self._weak.setdefault(canonical(split[0]), (name, definition))
                self._weak.setdefault(canonical(split[1]), (name, definition))
        for key, value in list(self.entries.items()):
            for variant in _variants(key):
                self._weak.setdefault(variant, value)

    # [@ANCHOR: knowledge:glossary_linker_index_lookup]
    # Verified by [@ANCHOR: test_glossary_linker_lookup_ignores_case_plural_hyphen_and_acronym]
    def lookup(self, word):
        """(name, definition) of the glossary entry the word means, or None."""
        key = canonical(word)
        if not key:
            return None
        found = self.entries.get(key)
        if found:
            return found
        found = self._weak.get(key)
        if found:
            return found
        split = _paren_split(unescape(_TAG.sub("", word or "")))
        if split:
            return self.lookup(split[0]) or self.lookup(split[1])
        for variant in _variants(key):
            found = self.entries.get(variant)
            if found:
                return found
        return None


GLOSSARY_PATH = "/glossary"
SKIP_TAGS = frozenset(("a", "code", "pre", "kbd", "samp", "script", "style", "textarea", "select", "option", "button", "label", "svg",
                       "h1", "h2", "h3", "h4", "h5", "h6", "title", "head", "noscript", "math", "template"))
VOID_TAGS = frozenset(("area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"))
SECTION_TAGS = frozenset(("h1", "h2"))
SHORT_TERM = 3  # a key of this many letters or fewer matches only the way the glossary writes it
_TOKEN = re.compile(r"<!--.*?-->|<![^>]*>|<\?.*?\?>|</?[A-Za-z][^\s/>]*(?:\"[^\"]*\"|'[^']*'|[^>\"'])*>|[^<]+|<", re.S)
_TAG_NAME = re.compile(r"</?([A-Za-z][^\s/>]*)")
_NO_GLOSSARY = re.compile(r".*?(?:\bdata-no-glossary\b|\bclass\s*=\s*[\"'][^\"']*\bglossary-(?:term|def)\b)", re.I | re.S)


# [@ANCHOR: knowledge:glossary_linker_index_keys]
def index_keys(index):
    """[(key, surfaces)] for every word the index answers to: its entries, their plural/singular forms and acronyms. `surfaces` is the
    set of ways the glossary writes the key (used for the short ones)."""
    surfaces = {}
    for key, (name, _definition) in index.entries.items():
        surfaces.setdefault(key, set()).add(name)
        split = _paren_split(name)
        if split:
            for part in split:
                surfaces.setdefault(canonical(part), set()).add(part.strip())
    keys = set(index.entries) | set(index._weak) | set(surfaces)
    return [(key, surfaces.get(key, set())) for key in keys if re.search("[a-z]", key)]


# [@ANCHOR: knowledge:glossary_linker_class]
# Verified by [@ANCHOR: test_glossary_linker_links_a_word_after_an_entity]
class GlossaryLinker:
    """Links the glossary words of HTML text. `rows` is [(name, definition, alias_for)] as GlossaryIndex takes them."""

    # [@ANCHOR: knowledge:glossary_linker_init]
    def __init__(self, rows, href=GLOSSARY_PATH):
        self.index = GlossaryIndex(rows)
        self.href = href
        self._surfaces = {}
        patterns = []
        for key, surfaces in sorted(index_keys(self.index), key=lambda item: (-len(item[0]), item[0])):
            self._surfaces[key] = surfaces
            patterns.append(r"[\s\-]+".join(re.escape(word) for word in key.split()))
        self._pattern = re.compile(r"(?<![\w\-&#'’])(?:%s)(?![\w\-]|'s\w|’s\w)" % "|".join(patterns), re.I) if patterns else None

    # [@ANCHOR: knowledge:glossary_linker_match_entry]
    def _entry_for(self, text):
        """The (name, definition) the matched text means, or None (a short term written another way than the glossary writes it)."""
        found = self.index.lookup(text)
        if not found:
            return None
        key = canonical(text)
        if len(key) <= SHORT_TERM and " ".join(text.split()) not in self._surfaces.get(key, ()):
            return None
        return found

    # [@ANCHOR: knowledge:glossary_linker_link]
    # Verified by [@ANCHOR: test_glossary_linker_links_first_mention_per_section]
    def link(self, html_text, prefix="glossary-def-"):
        """`html_text` with the first mention of each glossary word in each section linked, as the module docstring says. `prefix`
        starts the ids of the definition spans (a page that links several fragments gives each its own)."""
        if not html_text or not self._pattern:
            return html_text
        out, stack, seen, count = [], [], set(), 0
        open_names, skipping = {}, 0  # how many of each name are open, and how many open elements are skipped (no scan of the stack per token)
        for token in _TOKEN.findall(str(html_text)):
            if token.startswith("<") and len(token) > 1 and token[1] not in "!?":
                name = (_TAG_NAME.match(token).group(1) if _TAG_NAME.match(token) else "").lower()
                closing = token.startswith("</")
                if closing:
                    if open_names.get(name):
                        while stack:  # each element is pushed and popped once: linear in the document
                            popped, skipped = stack.pop()
                            open_names[popped] -= 1
                            skipping -= skipped
                            if popped == name:
                                break
                elif name:
                    if name in SECTION_TAGS:
                        seen.clear()
                    if name not in VOID_TAGS and not token.endswith("/>"):
                        skipped = name in SKIP_TAGS or bool(_NO_GLOSSARY.match(token))
                        stack.append((name, skipped))
                        open_names[name] = open_names.get(name, 0) + 1
                        skipping += skipped
                out.append(token)
            elif token.startswith("<") or skipping:
                out.append(token)
            else:
                pieces, position = [], 0
                for match in self._pattern.finditer(token):
                    found = self._entry_for(match.group(0))
                    if not found:
                        continue
                    key = canonical(found[0])
                    if key in seen:
                        continue
                    seen.add(key)
                    count += 1
                    ident = "%s%d" % (prefix, count)
                    pieces.append(token[position:match.start()])
                    pieces.append("<a class='glossary-term glossary-link' href='%s#term-%s' aria-describedby='%s'>%s</a>"
                                  "<span class='glossary-def' id='%s' hidden>%s</span>" % (
                                      escape(self.href, quote=True), escape(term_slug(found[0]), quote=True), ident, match.group(0),
                                      ident, escape(found[1][:MAX_DEFINITION], quote=True)))
                    position = match.end()
                pieces.append(token[position:])
                out.append("".join(pieces))
        return "".join(out)
