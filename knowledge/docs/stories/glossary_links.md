# Story: Glossary Words Link to the Glossary

## Summary [@ANCHOR: story_glossary_links]

This story is how a word such as "SFI" or "ionosphere" on any page becomes a link to its glossary entry with a definition that shows on hover, keyboard focus and tap. This module holds the machinery; the glossary data belongs to another module (ham_training), which inherits the `knowledge.glossary` model and answers `_rows()`. A page asks `env["knowledge.glossary"].link(html)`, or a template calls `hams_glossary_link(html)` or wraps its body in `<t t-call="knowledge.glossary_linked">`. With no data module installed nothing is linked.

## Scenario
A reader sees "the SFI is 120" in a report and wants to know what SFI is.

## Process
1. `GlossaryLinker.link` `[@ANCHOR: knowledge:glossary_linker_link]` walks the HTML. It links the first mention of each glossary word in each section (a section starts at each h1 or h2), case-insensitively, whole words only, longest term first. A term of three letters or fewer matches only as the glossary writes it.
2. It never links inside headings, links, code, pre, kbd, samp, script, style, form controls and labels, buttons, svg, an element with `data-no-glossary`, glossary markup already present, or an attribute.
3. Each link is `<a class="glossary-term glossary-link" href="/glossary#term-x" aria-describedby="ID">` followed by a hidden `<span class="glossary-def" id="ID">definition</span>`, so a screen reader gets the definition with no script.
4. `GlossaryPage` `[@ANCHOR: knowledge:glossary_page_interaction]` starts the bubble (`glossary_tooltip.js`) on the page's main: hover (the bubble stays while the pointer is on it), focus, and tap (the first tap shows the definition, the second follows the link); Escape closes it. Clicking goes to the glossary entry.
5. `glossary.scss` draws the words with a dotted underline, the colour of the text around them and the help cursor, so they differ from page links by line style and not by colour, with a solid focus ring.

## Technical Details
- Provider: `knowledge.glossary` `[@ANCHOR: knowledge:glossary_provider_class]`; the index and its pattern are cached until the data module calls `clear_glossary_cache`.
- Template helper: `ir.qweb._prepare_environment` `[@ANCHOR: knowledge:glossary_qweb_helper]`, on the extension class `IrQweb` (`_inherit = "ir.qweb"`) `[@ANCHOR: knowledge:glossary_qweb_class]`, an abstract model with no fields of its own: it only overrides `_prepare_environment(values)`, so it adds no table and no access rule. For each render it puts `hams_glossary_link(html)` into the template values once (an existing one is kept), a function that returns the HTML as `Markup` with the glossary words linked and a counter that gives each call its own definition ids (`glossary-def-1-`, `glossary-def-2-`), and an empty string for empty input. It raises nothing itself; the HTML it is given is the template's own, already escaped or marked safe, and linking only wraps words in anchors.
## Reference
- `GlossaryLinker` `[@ANCHOR: knowledge:glossary_linker_class]`: built from the rows (`__init__` `[@ANCHOR: knowledge:glossary_linker_init]`), one regular expression of every word the glossary knows, longest first. `_entry_for` `[@ANCHOR: knowledge:glossary_linker_match_entry]` says which entry a match means and refuses a short term written another way than the glossary writes it. `index_keys` `[@ANCHOR: knowledge:glossary_linker_index_keys]` lists the words (entries, plural and singular forms, acronyms).
- `GlossaryIndex` `[@ANCHOR: knowledge:glossary_linker_index]`: which entry a word means (`__init__` `[@ANCHOR: knowledge:glossary_linker_index_init]`, `lookup` `[@ANCHOR: knowledge:glossary_linker_index_lookup]`: ignoring case, spacing, hyphens, a trailing "(ACRONYM)", plural or singular). `canonical` `[@ANCHOR: knowledge:glossary_linker_canonical]` reduces a word to its lookup key, `_paren_split` `[@ANCHOR: knowledge:glossary_linker_paren_split]` splits "Name (ACRONYM)", `_variants` `[@ANCHOR: knowledge:glossary_linker_variants]` gives the plural or singular, `term_slug` `[@ANCHOR: knowledge:glossary_linker_term_slug]` is the `#term-` anchor of an entry and `anchors` `[@ANCHOR: knowledge:glossary_linker_anchors]` maps names to them.
- The provider answers `_rows` `[@ANCHOR: knowledge:glossary_provider_rows]`, `_fingerprint` `[@ANCHOR: knowledge:glossary_provider_fingerprint]` (changes whenever the rows do) and keeps one linker per database while the fingerprint is the same (`_linker` `[@ANCHOR: knowledge:glossary_provider_linker]`); `link` `[@ANCHOR: knowledge:glossary_provider_link]` is what pages call.
- The bubble: `installGlossaryTooltips` `[@ANCHOR: knowledge:glossary_tooltip_hover_focus_tap]` (hover, focus, tap, Escape), `definitionOf` `[@ANCHOR: knowledge:glossary_tooltip_definition_of]` (the text of the definition span the word points to) and `placeBubble` `[@ANCHOR: knowledge:glossary_tooltip_place_bubble]` (under the word, above it when there is no room, inside the viewport), `startOnPage` `[@ANCHOR: knowledge:glossary_tooltip_start_on_page]` (the bubble on a page's main when it has glossary words; the page interaction's `start` `[@ANCHOR: knowledge:glossary_page_start]` and `destroy` `[@ANCHOR: knowledge:glossary_page_destroy]` call it).

### Verification [@ANCHOR: test_glossary_linker_links_first_mention_per_section]

`tests/test_glossary_linker.py` checks the linking rules on strings (first mention per section, whole words, longest first, short terms, skip zones, attributes, escaping, ids) and the provider and template helper against the database. `static/tests/glossary_tooltip.test.js` (run by `tests/test_knowledge_hoot.py`) checks the bubble on hover, focus, Escape and tap.

A manual article page (`/manual/<slug>`) passes its compiled body through the helper, so its glossary words link too.

### Manual verification

`tests/test_glossary_manual.py` renders an article as a public visitor and checks the first mention in each section is linked, a word inside a page link is not, and the definition is in the page.
