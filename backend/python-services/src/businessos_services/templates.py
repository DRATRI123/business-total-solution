import re
from collections.abc import Mapping

VARIABLES = ("name", "contact_person", "business_name")

_PLACEHOLDER = re.compile(r"\{\{(.*?)\}\}", re.DOTALL)
_CONTROL = re.compile(r"[\x00-\x1f\x7f\x85\u2028\u2029]+")


def problem(template: str) -> str | None:
    """Why a template cannot be used, or None."""
    for found in _PLACEHOLDER.finditer(template):
        if found[1].strip() not in VARIABLES:
            allowed = ", ".join(f"{{{{{v}}}}}" for v in VARIABLES)
            return f"unknown variable {found[0][:40]}; use {allowed}"
    rest = _PLACEHOLDER.sub("", template)
    if "{{" in rest or "}}" in rest:
        return "unbalanced {{ }}"
    return None


def values(name: str | None, contact_person: str | None, business_name: str) -> dict[str, str]:
    """Every variable gets a printable single-line value; missing ones fall back to the name."""

    def clean(v: str | None) -> str:
        return _CONTROL.sub(" ", v or "").strip()

    display = clean(name) or "Customer"
    return {
        "name": display,
        "contact_person": clean(contact_person) or display,
        "business_name": clean(business_name),
    }


def render(template: str, variables: Mapping[str, str]) -> str:
    # One pass: braces inside a customer's name are never expanded again.
    return _PLACEHOLDER.sub(lambda m: variables[m[1].strip()], template)


def positional(template: str, variables: Mapping[str, str]) -> list[str]:
    """Values in order of appearance, for providers with numbered template parameters."""
    return [variables[m[1].strip()] for m in _PLACEHOLDER.finditer(template)]
