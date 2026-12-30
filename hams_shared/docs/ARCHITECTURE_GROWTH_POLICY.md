# Keeping large programs from becoming monoliths

Approved by Bruce, 2026-12-30. It applies to hams_com and hams_open. These four rules are the whole process.

1. **Declared layers.** Each large program declares its layers or parts and which may depend on which. A check fails a change that
   adds a dependency the wrong way. Violations that already exist are listed in a baseline, which may only get shorter.
2. **New subsystems start separate.** A new subsystem starts as its own crate or module, and its to-do says where it goes before any
   code is written. The check fails a new source file that the program's module map does not list.
3. **Large files that keep growing** get a warning (it does not block). Put the new code in its own module.
4. **Review again after growth.** When a program has grown by a set amount since its last recorded architecture review, lint says so
   (it does not block). Review it, then record the review.

## How it is checked

Lint runs these when relevant files change; none of them uses cargo.

- Rules 1 and 2: a check driven by the program's module map. The relay's is "relay layering" (`tools/check_relay_layers.py`, map in
  hams_com `daemons/hams_local_relay/docs/layers.json`), at the level of the top-level modules of `src/` and the member crates. Other
  programs have no map yet; their maps are to-dos, and until then rules 1 and 2 are followed by hand.
- Rules 3 and 4: `tools/check_program_growth.py`, configured in each repository's `docs/programs.json`. A file warns when it is over
  `file_lines` and a change makes it longer. A program warns when it is more than `review_growth_percent` larger than at its last
  recorded review. After a review, record it and commit the file:

      python3 hams_shared/tools/check_program_growth.py <repo> --record daemons/radioctl

  The first entries in `docs/programs.json` are starting sizes (2026-12-30), not reviews.
