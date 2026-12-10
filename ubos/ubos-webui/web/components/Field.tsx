import { useState } from 'preact/hooks';
import type { ComponentChildren, GenericEventHandler, InputHTMLAttributes } from 'preact';

export interface FieldProps {
  label: ComponentChildren;
  desc?: ComponentChildren;
  value?: string | number;
  onInput?: GenericEventHandler<HTMLInputElement>;
  type?: 'text' | 'number' | 'password';
  placeholder?: string;
  disabled?: boolean;
  required?: boolean;
  min?: number | string;
  max?: number | string;
  step?: number | string;
  maxlength?: number;
  unit?: ComponentChildren;
  /** Dims the row as one the form's current mode does not read; `.fld.off` says why. */
  off?: boolean;
  /** Why the value cannot be saved. It shows in place of `desc` and marks the input invalid. */
  error?: string;
  class?: string;
}

export default function Field({
  label,
  desc,
  value,
  onInput,
  type = 'text',
  placeholder,
  disabled,
  required,
  min,
  max,
  step,
  maxlength,
  unit,
  off,
  error,
  class: extra,
}: FieldProps) {
  const isPassword = type === 'password';
  const [visible, setVisible] = useState(false);
  // Preact types an input's attributes as one variant per `type`, so
  // the type is spread from a literal per branch rather than a union.
  const typeAttr: InputHTMLAttributes<HTMLInputElement> =
    type === 'number'
      ? { type: 'number' }
      : isPassword && !visible
        ? { type: 'password' }
        : { type: 'text' };

  return (
    <label class={'fld' + (off ? ' off' : '') + (error ? ' bad' : '') + (extra ? ' ' + extra : '')}>
      <span class="fldText">
        <span class="fldLabel">{label}</span>
        {error || desc ? <span class="fldDesc">{error || desc}</span> : null}
      </span>
      <span class={'fldCtl' + (unit ? ' hasUnit' : '') + (isPassword ? ' hasPw' : '')}>
        <input
          {...typeAttr}
          value={value}
          onInput={onInput}
          placeholder={placeholder}
          disabled={disabled}
          required={required}
          min={min}
          max={max}
          step={step}
          maxlength={maxlength}
          aria-invalid={error ? true : undefined}
        />
        {isPassword ? (
          <button
            type="button"
            class="pwToggle"
            disabled={disabled}
            onClick={(e) => {
              e.preventDefault();
              setVisible((v) => !v);
            }}
            aria-label={visible ? 'Hide password' : 'Show password'}
          >
            <svg viewBox="0 0 16 16">
              {visible ? (
                <path d="M15.5,7.8C14.3,4.7,11.3,2.6,8,2.5C4.7,2.6,1.7,4.7,0.5,7.8c0,0.1,0,0.2,0,0.3c1.2,3.1,4.1,5.2,7.5,5.3c3.3-0.1,6.3-2.2,7.5-5.3C15.5,8.1,15.5,7.9,15.5,7.8z M8,12.5c-2.7,0-5.4-2-6.5-4.5c1-2.5,3.8-4.5,6.5-4.5s5.4,2,6.5,4.5C13.4,10.5,10.6,12.5,8,12.5z M8,5C6.3,5,5,6.3,5,8s1.3,3,3,3s3-1.3,3-3S9.7,5,8,5z M8,10c-1.1,0-2-0.9-2-2s0.9-2,2-2s2,0.9,2,2S9.1,10,8,10z" />
              ) : (
                <path d="M2.6,11.3l0.7-0.7C2.6,9.8,1.9,9,1.5,8c1-2.5,3.8-4.5,6.5-4.5c0.7,0,1.4,0.1,2,0.4l0.8-0.8C9.9,2.7,9,2.5,8,2.5C4.7,2.6,1.7,4.7,0.5,7.8c0,0.1,0,0.2,0,0.3C1,9.3,1.7,10.4,2.6,11.3z M6,7.9c0.1-1,0.9-1.8,1.8-1.8l0.9-0.9C7.2,4.7,5.5,5.6,5.1,7.2C5,7.7,5,8.3,5.1,8.8L6,7.9z M15.5,7.8c-0.6-1.5-1.6-2.8-2.9-3.7L15,1.7L14.3,1L1,14.3L1.7,15l2.6-2.6c1.1,0.7,2.4,1,3.7,1.1c3.3-0.1,6.3-2.2,7.5-5.3C15.5,8.1,15.5,7.9,15.5,7.8z M10,8c0,1.1-0.9,2-2,2c-0.3,0-0.7-0.1-1-0.3L9.7,7C9.9,7.3,10,7.6,10,8z M8,12.5c-1,0-2.1-0.3-3-0.8l1.3-1.3c1.4,0.9,3.2,0.6,4.2-0.8c0.7-1,0.7-2.4,0-3.4l1.4-1.4c1.1,0.8,2,1.9,2.6,3.2C13.4,10.5,10.6,12.5,8,12.5z" />
              )}
            </svg>
          </button>
        ) : null}
        {unit ? <span class="fldUnit">{unit}</span> : null}
      </span>
    </label>
  );
}
