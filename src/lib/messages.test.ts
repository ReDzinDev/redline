import { describe, expect, it } from "vitest";
import { formatApiError, formatCaptureError, MESSAGES } from "./messages";

describe("formatCaptureError", () => {
  it("maps every capture error code to plain-word user copy", () => {
    expect(formatCaptureError("nothing_selected")).toBe(MESSAGES.captureErrors.nothing_selected);
    expect(formatCaptureError("elevated_target")).toBe(MESSAGES.captureErrors.elevated_target);
    expect(formatCaptureError("selection_too_long")).toBe(
      MESSAGES.captureErrors.selection_too_long,
    );
    expect(formatCaptureError("clipboard_busy")).toBe(MESSAGES.captureErrors.clipboard_busy);
    expect(formatCaptureError("clipboard_changed")).toBe(MESSAGES.captureErrors.clipboard_changed);
    expect(formatCaptureError("unknown_code")).toBe(MESSAGES.captureErrors.default);
    for (const code of ["__proto__", "constructor", "toString", "hasOwnProperty"]) {
      expect(formatCaptureError(code)).toBe(MESSAGES.captureErrors.default);
    }
  });
});

describe("formatApiError", () => {
  it("maps all OpenRouter AI error codes with the spec next steps", () => {
    expect(formatApiError({ code: "ai_no_key", detail: null, retryAfterSecs: null }).nextStep).toBe(
      "settings",
    );
    expect(
      formatApiError({ code: "ai_bad_request", detail: "Bad model", retryAfterSecs: null })
        .nextStep,
    ).toBe("settings");
    expect(
      formatApiError({ code: "ai_unauthorized", detail: null, retryAfterSecs: null }).nextStep,
    ).toBe("settings");
    expect(
      formatApiError({ code: "ai_payment_required", detail: "No credits", retryAfterSecs: null })
        .nextStep,
    ).toBe("credits");
    expect(
      formatApiError({ code: "ai_forbidden", detail: "Blocked", retryAfterSecs: null }).nextStep,
    ).toBe("try_another_model");
    expect(
      formatApiError({ code: "ai_no_provider", detail: null, retryAfterSecs: null }).nextStep,
    ).toBe("settings");
    expect(
      formatApiError({ code: "ai_bad_gateway", detail: null, retryAfterSecs: null }).nextStep,
    ).toBe("retry_or_model");
    expect(
      formatApiError({ code: "ai_network", detail: null, retryAfterSecs: null }).nextStep,
    ).toBe("retry");
    expect(
      formatApiError({ code: "ai_cut_off", detail: null, retryAfterSecs: null }).nextStep,
    ).toBe("retry");
    expect(
      formatApiError({ code: "ai_mid_stream", detail: null, retryAfterSecs: null }).nextStep,
    ).toBe("retry");
    expect(formatApiError({ code: "ai_empty", detail: null, retryAfterSecs: null }).nextStep).toBe(
      "retry",
    );
  });

  it("formats 429 rate-limit messages with and without Retry-After", () => {
    const withSeconds = formatApiError({
      code: "ai_rate_limited",
      detail: null,
      retryAfterSecs: 15,
    });
    expect(withSeconds.headline).toContain("15 s");
    expect(withSeconds.nextStep).toBe("retry");

    const withoutSeconds = formatApiError({
      code: "ai_rate_limited",
      detail: null,
      retryAfterSecs: null,
    });
    expect(withoutSeconds.headline).toContain("in a moment");
    expect(withoutSeconds.nextStep).toBe("retry");
  });

  it("presents a 401 for a key that has worked as temporary, unlike a rejected key", () => {
    const unverified = formatApiError({
      code: "ai_key_unverified",
      detail: "User not found.",
      retryAfterSecs: null,
    });
    expect(unverified.headline).toContain("Couldn't verify the OpenRouter key right now");
    expect(unverified.detail).toBe("User not found.");
    expect(unverified.nextStep).toBe("retry");

    const rejected = formatApiError({
      code: "ai_unauthorized",
      detail: null,
      retryAfterSecs: null,
    });
    expect(rejected.headline).toContain("didn't accept the key");
    expect(rejected.nextStep).toBe("settings");
  });

  it("maps non-AI system error codes without falling back to generic prose", () => {
    const codes = [
      "selection_too_long",
      "clipboard_busy",
      "clipboard_changed",
      "paste_failed",
      "accept_stale",
      "accept_in_progress",
      "empty_accept",
      "invalid_model",
      "invalid_action",
      "hotkey_conflict",
      "hotkey_invalid",
      "invalid_provider",
      "invalid_dictionary_word",
      "invalid_lint_rule",
      "secret_store_error",
      "settings_unreadable",
      "settings_save_failed",
      "autostart_error",
      "history_error",
      "usage_error",
      "updater_error",
      "opener_error",
      "lint_failed",
    ];
    for (const code of codes) {
      const formatted = formatApiError({ code, detail: "detail", retryAfterSecs: null });
      expect(formatted.headline).not.toBe("Something went wrong.");
      expect(formatted.headline.length).toBeGreaterThan(0);
    }
  });

  it("falls back to the default copy for prototype property names", () => {
    for (const code of ["__proto__", "constructor", "toString", "hasOwnProperty"]) {
      expect(formatApiError({ code, detail: "detail", retryAfterSecs: null })).toEqual({
        headline: "Something went wrong.",
        detail: "detail",
        nextStep: "retry",
      });
    }
  });
});

describe("usage and key test formatters", () => {
  it("formats zero, tiny, small, and dollar spend cleanly", () => {
    expect(MESSAGES.usage.formatSpend(0)).toBe("$0.00");
    expect(MESSAGES.usage.formatSpend(0.00003)).toBe("< $0.0001");
    expect(MESSAGES.usage.formatSpend(0.0125)).toBe("$0.0125");
    expect(MESSAGES.usage.formatSpend(1.5)).toBe("$1.50");
    expect(MESSAGES.usage.formatRequests(1)).toBe("1 rewrite");
    expect(MESSAGES.usage.formatRequests(4)).toBe("4 rewrites");
  });

  it("includes OpenRouter daily/weekly/monthly spend in key test output when present", () => {
    const withUsage = MESSAGES.settings.formatKeyTestSuccess({
      label: "dev-key",
      limitRemaining: 0.45,
      usageDaily: 0.0012,
      usageWeekly: 0.005,
      usageMonthly: 0.02,
    });
    expect(withUsage).toContain("dev-key");
    expect(withUsage).toContain("$0.4500");
    expect(withUsage).toContain("$0.0012 today");
    expect(withUsage).toContain("$0.0050 week");
    expect(withUsage).toContain("$0.0200 month");

    const withoutUsage = MESSAGES.settings.formatKeyTestSuccess({
      label: null,
      limitRemaining: null,
      usageDaily: null,
      usageWeekly: null,
      usageMonthly: null,
    });
    expect(withoutUsage).toBe("Key valid — no limit on this key");
  });
});
