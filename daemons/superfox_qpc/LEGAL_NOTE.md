# Case law behind the 17 USC 102(b) paragraph

Prepared by Claude, 2026-12-24. This is not legal advice. As far as we know, no ruling addresses code tables of this
kind (the information positions of an error correcting code). We did not run an exhaustive search, and did not check
for later history beyond what is stated. Each item was checked against the text at the URL given.

The statute: "In no case does copyright protection for an original work of authorship extend to any idea, procedure,
process, system, method of operation, concept, principle, or discovery ..." (17 USC 102(b),
https://www.law.cornell.edu/uscode/text/17/102).

## Cases that help

* **Computer Associates v. Altai**, 982 F.2d 693 (2d Cir. 1992). Held that program elements dictated by external
  factors, including the compatibility requirements of other programs, are filtered out before comparing for
  infringement. Limit: a test for non-literal program structure, not a ruling on tables.
  https://openjurist.org/982/f2d/693
  Its abstraction-filtration-comparison test has since been widely adopted by other federal circuits. CourtListener
  listed 277 later court opinions citing this decision (checked 2026-12-25:
  https://www.courtlistener.com/?q=cites%3A(9483731+OR+9483732+OR+597418)&type=o&stat_Published=on&stat_Unpublished=on).
* **Lotus v. Borland**, 49 F.3d 807 (1st Cir. 1995), affirmed by an equally divided Supreme Court, 516 U.S. 233.
  Held a menu command hierarchy to be an uncopyrightable method of operation. Limit: the tie sets no Supreme Court
  precedent, and other circuits have declined to follow it (see Mitel below).
  https://openjurist.org/49/f3d/807 and https://openjurist.org/516/us/233
* **Lexmark v. Static Control**, 387 F.3d 522 (6th Cir. 2004). Said that to the extent compatibility requires a
  particular code sequence, the merger and scenes a faire doctrines generally preclude copyright in it, and vacated a
  preliminary injunction. Limit: a preliminary injunction appeal about a small printer program, with the facts left
  to the district court. https://openjurist.org/387/f3d/522
* **Feist v. Rural Telephone**, 499 U.S. 340 (1991). Held that facts are not copyrightable and that effort alone does
  not make a compilation original. Limit: an original selection or arrangement can still be protected.
  https://www.law.cornell.edu/supremecourt/text/499/340
* **Sega v. Accolade**, 977 F.2d 1510 (9th Cir. 1992). Held that disassembling a program to reach its unprotected
  functional elements, for a legitimate reason and with no other way in, is fair use. Limit: a fair use ruling, not
  one that any given table is uncopyrightable. (Our recovery did not disassemble anything.)
  https://openjurist.org/977/f2d/1510
* **Google v. Oracle**, 593 U.S. 1 (2021). Held that reimplementing part of the Java API was fair use. Limit: the
  Court assumed, only for argument, that the API was copyrightable, and did not decide it.
  https://www.law.cornell.edu/supremecourt/text/18-956
* **Apple v. Microsoft**, 35 F.3d 1435 (9th Cir. 1994). Gave a graphical interface only "thin" protection against
  virtually identical copying, given licensing and the few ways to express its ideas. Limit: about screen displays;
  weak relevance here. https://openjurist.org/35/f3d/1435
* **SAS Institute v. World Programming**, CJEU C-406/10 (2012). Held that a program's functionality, programming
  language and data file formats are not protected expression under the EU software directive (91/250). Limit: EU
  law, and the court did not rule out other protection for an author's own intellectual creation under other law.
  https://eur-lex.europa.eu/legal-content/EN/TXT/HTML/?uri=CELEX:62010CJ0406

## Treaties

* **WIPO Copyright Treaty, art. 2**: "Copyright protection extends to expressions and not to ideas, procedures,
  methods of operation or mathematical concepts as such." https://www.wipo.int/wipolex/en/text/295166
* **TRIPS, art. 9(2)**: the same sentence in substance. TRIPS is a World Trade Organization agreement, not a WIPO
  treaty. https://www.wto.org/english/docs_e/legal_e/27-trips_04_e.htm

These bind the member states; how each applies the rule to a particular table is its own law.

## The other side

* **CDN v. Kapes**, 197 F.3d 1256 (9th Cir. 1999). Held that coin prices a publisher arrived at by its own judgment
  were original enough for copyright. A table of positions chosen with judgment could be argued the same way.
  Limit: about price estimates, not values a system needs in order to interoperate.
  https://openjurist.org/197/f3d/1256
* **Mitel v. Iqtel**, 124 F.3d 1366 (10th Cir. 1997). Declined to follow Lotus's blanket rule that a method of
  operation can contain no protectable expression, but still denied relief because the command codes were largely
  unoriginal and otherwise scenes a faire. https://openjurist.org/124/f3d/1366

## Two points about the approved paragraph

1. "Would not allow the copyrighting of these code tables in any case" is stronger than these authorities show. The
   paragraph's "probably" and "legally moot" carry that uncertainty; Kapes is the main argument the other way.
2. "Required by WIPO treaties": WCT art. 2 is a WIPO treaty; TRIPS, which states the same rule, is a WTO one.

Also: copyright is not the only question. Contract or license terms and patents are separate, and this note does not
cover them.
