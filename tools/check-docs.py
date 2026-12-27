"""Check local Markdown file links, module coverage and maintenance entry points."""
import re
from pathlib import Path
from urllib.parse import unquote, urlsplit

root = Path(__file__).resolve().parents[1]
pages = [root / "README.md", root / "AGENTS.md"]
for folder in ("docs", "Design", "protocols"):
    pages.extend(sorted((root / folder).rglob("*.md")))
errors = []
links = 0


def require(path, origin):
    if not path.is_relative_to(root) or not path.exists():
        errors.append(f"{origin}: missing or external path {path}")


for page in pages:
    require(page, "entry")
    if not page.exists():
        continue
    fenced = False
    for number, line in enumerate(page.read_text(encoding="utf-8").splitlines(), 1):
        if line.lstrip().startswith("```"):
            fenced = not fenced
        if fenced:
            continue
        for href in re.findall(r"\]\(([^)]+)\)", line):
            url = urlsplit(href)
            if url.scheme or not url.path:
                continue
            links += 1
            require((page.parent / unquote(url.path)).resolve(),
                    f"{page.relative_to(root)}:{number}")
    if fenced:
        errors.append(f"{page}: unclosed code block")

for source in (root / "src").glob("*.rs"):
    require(root / "docs/modules" / (source.stem + ".md"), source.name)
for folder in ("modules", "decisions"):
    directory = root / "docs" / folder
    index = (directory / "README.md").read_text(encoding="utf-8")
    for page in directory.glob("*.md"):
        if page.name != "README.md" and f"]({page.name})" not in index:
            errors.append(f"{page.name} missing from {folder} index")

if errors:
    raise SystemExit("\n".join(errors))
print(f"PASS {len(pages)} Markdown files, {links} local links, module and decision indexes")
