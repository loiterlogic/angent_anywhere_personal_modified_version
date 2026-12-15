"""Lossless model + thinking selections in AA's existing opaque selection IDs."""
import base64
import json

from connector.runtime_protocol.models import (
    RuntimeModelCatalog,
    RuntimeModelItem,
    RuntimeReasoningItem,
)

from .definitions import AcpError

PREFIX = "acp-selection:"


def selection_id(model, effort):
    return PREFIX + base64.urlsafe_b64encode(json.dumps([model, effort], separators=(",", ":")).encode()).decode()


def decode_selection(value):
    if not isinstance(value, str) or not value.startswith(PREFIX):
        return {"model": value}
    try:
        model, effort = json.loads(base64.urlsafe_b64decode(value[len(PREFIX):]))
        if not isinstance(model, str) or not isinstance(effort, str):
            raise TypeError()
        return {"model": model, "effort": effort}
    except (ValueError, TypeError, UnicodeError) as error:
        raise AcpError("invalid_selection", "模型与推理强度选择无效。") from error


def _reasoning_items(model: str, value: dict, efforts: list[dict]) -> tuple[RuntimeReasoningItem, ...]:
    """Per-model levels when the dialect publishes them, else the shared effort list.

    ACP has one global ``thought_level`` select, but an agent can offer a
    different ladder per model (Raccoon's frozen profile does). A model option
    may carry ``_meta.aa.reasoning`` with that model's own rows; clients must
    never show a level the selected model cannot actually use.
    """
    meta = value.get("_meta")
    aa = meta.get("aa") if isinstance(meta, dict) else None
    rows = aa.get("reasoning") if isinstance(aa, dict) else None
    if isinstance(rows, list) and rows:
        custom = []
        for row in rows:
            if not isinstance(row, dict):
                continue
            effort = row.get("value")
            if not isinstance(effort, str) or not effort:
                continue
            custom.append(
                RuntimeReasoningItem(
                    id=effort,
                    title=str(row.get("name") or effort),
                    selection_id=selection_id(model, effort),
                    description=(str(row["description"]) if isinstance(row.get("description"), str) else None),
                    default=bool(row.get("default")),
                )
            )
        if custom:
            return tuple(custom)
    return tuple(
        RuntimeReasoningItem(
            id=effort["value"],
            title=effort["name"],
            selection_id=selection_id(model, effort["value"]),
        )
        for effort in efforts
    )


def model_catalog(snapshot, runtime: str) -> RuntimeModelCatalog:
    """Keep ACP selections typed until the shared wire projection."""
    efforts = [
        value
        for option in snapshot.options
        if option.get("category") == "effort" and option.get("type") == "select"
        for group in option.get("options", [])
        for value in group.get("options", [group])
    ]
    models = tuple(
        RuntimeModelItem(
            id=value["value"],
            title=value["name"],
            selection_id=value["value"],
            default=value["value"] == option.get("currentValue"),
            reasoning_items=_reasoning_items(value["value"], value, efforts),
        )
        for option in snapshot.options
        if option.get("category") == "model" and option.get("type") == "select"
        for group in option.get("options", [])
        for value in group.get("options", [group])
    )
    return RuntimeModelCatalog(runtime=runtime, revision=snapshot.revision, models=models)
