"""Sphinx configuration for the Horalux documentation."""

import re
from pathlib import Path

DOCS = Path(__file__).resolve().parent
ROOT = DOCS.parent

# Take the version from the workspace manifest (single source of truth).
_manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
_match = re.search(r'^version\s*=\s*"([^"]+)"', _manifest, re.MULTILINE)
release = _match.group(1) if _match else "0"
version = ".".join(release.split(".")[:2])

project = "Horalux"
author = "Horalux contributors"
copyright = "2026, Horalux contributors. MIT licence"

extensions = [
    "myst_parser",
    "sphinx_copybutton",
]

source_suffix = {".md": "markdown"}
root_doc = "index"
exclude_patterns = ["_build", "Thumbs.db", ".DS_Store", "requirements.txt"]

myst_enable_extensions = ["colon_fence", "deflist", "attrs_inline"]
myst_heading_anchors = 3

# Rust code in the developer documents may contain characters that Pygments'
# strict Rust lexer rejects; highlighting then falls back to relaxed mode.
suppress_warnings = ["misc.highlighting_failure"]

# Show `$ ` prompts in code blocks without copying them.
copybutton_prompt_text = r"\$ "
copybutton_prompt_is_regexp = True

html_theme = "furo"
html_title = "Horalux"
html_static_path = ["_static"]
html_theme_options = {
    "source_repository": "https://github.com/break-everything-dev/horalux/",
    "source_branch": "main",
    "source_directory": "docs/",
    "light_css_variables": {
        "color-brand-primary": "#b4581f",
        "color-brand-content": "#b4581f",
    },
    "dark_css_variables": {
        "color-brand-primary": "#f0a35e",
        "color-brand-content": "#f0a35e",
    },
}
