#!/usr/bin/env python3
"""The attribution of the CC BY-SA 4.0 models in a license file, from one source.

Usage: attribution.py <template> <out file>

scripts/licenses/models.txt holds the attribution of each model of testdata/models which a
release ships or simulates: a block per model, its first line `- <file>, "<title>".`, the blocks
apart by a blank line. A line `@MODELS <file> [<file> ...]@` of a template is replaced by the
blocks of those models in that order, a blank line between them; the rest of the template stays
as it is. The license files which carry the attribution are made from templates when they are
packed: LICENSE-DATA of @voxstrata/contract (crates/contracts/npm/LICENSE-DATA.in,
scripts/contract/pack-contract.sh) and of the showcase (scripts/release/showcase-LICENSE-DATA.in,
scripts/release/showcase.sh), and the preamble of the notice of @voxstrata/wasm
(scripts/licenses/preamble.txt, scripts/licenses/notices.py). Exit 1 naming a model which
models.txt does not hold; exit 2 on usage errors.
"""

import re
import sys
from pathlib import Path

MODELS = Path(__file__).resolve().parent / "models.txt"
PLACEHOLDER = re.compile(r"^@MODELS ([^@\n]+)@$", re.MULTILINE)
HEAD = re.compile(r'^- (\S+), "[^"\n]+"\.$')


class Unknown(Exception):
    """A model the source does not hold (exit 1)."""


def blocks(source: Path = MODELS) -> dict[str, str]:
    """The block of each model of the source, by its file name."""
    found = {}
    for block in source.read_text().strip("\n").split("\n\n"):
        head = HEAD.match(block.splitlines()[0])
        if head is None:
            raise Unknown(
                f'{source}: a block without its line - <file>, "<title>".: {block!r}'
            )
        found[head.group(1)] = block
    return found


def render(template: str, source: Path = MODELS) -> str:
    """The template with each placeholder replaced by the blocks of its models."""
    known = blocks(source)

    def models(match: re.Match) -> str:
        names = match.group(1).split()
        missing = [name for name in names if name not in known]
        if missing:
            raise Unknown(f"{', '.join(missing)}: no attribution in {source}")
        return "\n\n".join(known[name] for name in names)

    return PLACEHOLDER.sub(models, template)


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print("usage: attribution.py <template> <out file>", file=sys.stderr)
        return 2
    template, out = Path(argv[0]), Path(argv[1])
    try:
        out.write_text(render(template.read_text()))
    except Unknown as error:
        print(f"{template}: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
