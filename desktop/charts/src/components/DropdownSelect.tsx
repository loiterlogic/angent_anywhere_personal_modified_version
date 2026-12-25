import { useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "@/lib/appFormat";

export interface DropdownOption {
  value: string;
  label: string;
  disabled?: boolean;
}

export function DropdownSelect({
  ariaLabel,
  values,
  options,
  disabled = false,
  title = "",
  onChange,
}: {
  ariaLabel: string;
  values: string[];
  options: DropdownOption[];
  disabled?: boolean;
  title?: string;
  onChange: (values: string[]) => void;
}) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  const selectedLabels = useMemo(() => {
    const labels = new Map(options.map((option) => [option.value, option.label]));
    return values.map((value) => labels.get(value) || value);
  }, [options, values]);

  const display = useMemo(() => {
    if (!selectedLabels.length) return options[0]?.label || "";
    if (selectedLabels.length === 1) return selectedLabels[0];
    if (selectedLabels.length === 2) return selectedLabels.join("、");
    return `${selectedLabels[0]} 等 ${selectedLabels.length} 项`;
  }, [options, selectedLabels]);

  useEffect(() => {
    if (disabled) setOpen(false);
  }, [disabled]);

  useEffect(() => {
    if (!open) return undefined;
    const onDown = (event: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const selectedIndex = options.findIndex((option) =>
      option.value === "" ? values.length === 0 : values.includes(option.value)
    );
    setActive(selectedIndex >= 0 ? selectedIndex : 0);
  }, [open, options, values]);

  useEffect(() => {
    if (!open || active < 0) return;
    const item = listRef.current?.querySelector<HTMLElement>(
      `[data-index="${active}"]`
    );
    if (item) item.scrollIntoView({ block: "nearest" });
  }, [open, active]);

  function close(focusTrigger = false) {
    setOpen(false);
    if (focusTrigger) triggerRef.current?.focus();
  }

  function move(delta: number) {
    if (!options.length) return;
    let next = active;
    for (let step = 0; step < options.length; step += 1) {
      next = (next + delta + options.length) % options.length;
      if (!options[next].disabled) {
        setActive(next);
        break;
      }
    }
  }

  function toggle(index: number) {
    const option = options[index];
    if (!option || option.disabled) return;
    if (!option.value) {
      onChange([]);
      return;
    }
    const next = values.includes(option.value)
      ? values.filter((value) => value !== option.value)
      : [...values, option.value];
    onChange(next);
  }

  function onKeyDown(event: React.KeyboardEvent<HTMLButtonElement>) {
    if (disabled) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!open) setOpen(true);
      else move(event.key === "ArrowDown" ? 1 : -1);
    } else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      if (!open) setOpen(true);
      else if (active >= 0) toggle(active);
    } else if (event.key === "Escape" && open) {
      event.preventDefault();
      close();
    } else if (event.key === "Tab" && open) {
      setOpen(false);
    }
  }

  return (
    <div className="aa-dropdown" ref={rootRef}>
      <button
        ref={triggerRef}
        id={`usage-${ariaLabel}-trigger`}
        className="aa-dropdown-trigger"
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={ariaLabel}
        disabled={disabled}
        title={title || selectedLabels.join("、")}
        onClick={() => {
          if (disabled) return;
          setOpen((current) => !current);
        }}
        onKeyDown={onKeyDown}
      >
        <span className="aa-dropdown-value">{display}</span>
        <Icon name="chevron-down" size={13} className="aa-dropdown-caret" />
      </button>
      <div
        ref={listRef}
        className="aa-dropdown-menu"
        role="listbox"
        aria-label={ariaLabel}
        aria-multiselectable="true"
        hidden={!open}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            close(true);
          }
        }}
      >
        {options.map((option, index) => {
          const isSelected =
            !disabled &&
            (option.value === "" ? values.length === 0 : values.includes(option.value));
          return (
            <button
              key={`${option.value}-${index}`}
              type="button"
              className={`aa-dropdown-option${isSelected ? " is-selected" : ""}${
                index === active ? " is-active" : ""
              }`}
              role="option"
              aria-selected={isSelected}
              data-index={index}
              disabled={option.disabled}
              onMouseMove={() => {
                if (!option.disabled && index !== active) setActive(index);
              }}
              onClick={() => toggle(index)}
            >
              <span className="aa-dropdown-option-text">{option.label}</span>
              <svg
                className="aa-dropdown-check"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2.2"
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden="true"
              >
                <path d="M20 6 9 17l-5-5" />
              </svg>
            </button>
          );
        })}
      </div>
    </div>
  );
}
