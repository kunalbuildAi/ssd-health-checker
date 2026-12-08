import React from "react";
import type { CapybaraExplanation, CapybaraState } from "../types/report";

interface CapybaraMascotProps {
  capybara: CapybaraExplanation;
  reducedMotion?: boolean;
}

const STATE_BADGE_CLASS: Record<CapybaraState, string> = {
  Happy: "capy-badge--good",
  Sleeping: "capy-badge--calm",
  Curious: "capy-badge--curious",
  Worried: "capy-badge--attention",
  Urgent: "capy-badge--critical",
};

/**
 * Crisp pixel-art capybara companion rendered from real monitoring output.
 * Uses shape-rendering="crispEdges" on a 24x24 pixel grid and honors reduced-motion.
 */
export const CapybaraMascot: React.FC<CapybaraMascotProps> = ({
  capybara,
  reducedMotion = false,
}) => {
  const { state, state_label, headline, message, reassurance } = capybara;

  return (
    <section
      className={`capybara-card ${reducedMotion ? "capybara-card--static" : ""}`}
      aria-label="SSD Guardian capybara companion"
      data-capybara-state={state}
    >
      <div className="capybara-sprite-wrap">
        <svg
          className={`capybara-svg capybara-svg--${state.toLowerCase()}`}
          viewBox="0 0 24 24"
          width="96"
          height="96"
          role="img"
          aria-label={`Pixel-art capybara looking ${state_label.toLowerCase()}`}
          shapeRendering="crispEdges"
        >
          {/* Soft ground shadow */}
          <rect x="4" y="21" width="16" height="1" fill="var(--capy-shadow)" />

          {/* Ears */}
          <rect x="5" y="5" width="2" height="2" fill="#6F472B" />
          <rect x="6" y="6" width="1" height="1" fill="#4A2D19" />
          <rect x="13" y="4" width="2" height="2" fill="#6F472B" />
          <rect x="13" y="5" width="1" height="1" fill="#4A2D19" />

          {/* Body & Head silhouette (warm chestnut capybara fur) */}
          <rect x="4" y="11" width="12" height="8" fill="#8C5B39" />
          <rect x="5" y="10" width="10" height="1" fill="#8C5B39" />
          <rect x="6" y="19" width="2" height="2" fill="#6F472B" />
          <rect x="12" y="19" width="2" height="2" fill="#6F472B" />

          {/* Head */}
          <rect x="7" y="6" width="9" height="6" fill="#9E6A44" />
          <rect x="15" y="7" width="4" height="5" fill="#8C5B39" />
          <rect x="16" y="8" width="4" height="3" fill="#734A2D" />

          {/* Subtle fur highlight */}
          <rect x="8" y="7" width="5" height="1" fill="#B57E55" />
          <rect x="6" y="12" width="6" height="2" fill="#9E6A44" />

          {/* Snout / Nose */}
          <rect x="19" y="8" width="1" height="2" fill="#2F1D11" />
          <rect x="18" y="10" width="1" height="1" fill="#4A2D19" />

          {/* State-specific eyes, brows, and status pixel details */}
          {state === "Happy" && (
            <>
              {/* Happy curved eye + rosy cheek + yuzu orange on head */}
              <rect x="13" y="8" width="2" height="1" fill="#23160D" />
              <rect x="12" y="9" width="1" height="1" fill="#23160D" />
              <rect x="15" y="9" width="1" height="1" fill="#23160D" />
              <rect x="13" y="10" width="2" height="1" fill="#E68A6E" />
              {/* Yuzu fruit on head */}
              <rect x="9" y="4" width="3" height="2" fill="#F29E2E" />
              <rect x="10" y="3" width="1" height="1" fill="#3D8C56" />
            </>
          )}

          {state === "Sleeping" && (
            <>
              {/* Closed calm sleeping eye */}
              <rect x="13" y="9" width="3" height="1" fill="#23160D" />
              {/* Pixel Zzz */}
              <rect x="18" y="4" width="3" height="1" fill="var(--accent-info)" />
              <rect x="19" y="5" width="1" height="1" fill="var(--accent-info)" />
              <rect x="18" y="6" width="3" height="1" fill="var(--accent-info)" />
            </>
          )}

          {state === "Curious" && (
            <>
              {/* Wide alert eye + raised brow + question mark */}
              <rect x="13" y="7" width="2" height="1" fill="#23160D" />
              <rect x="13" y="8" width="2" height="2" fill="#23160D" />
              <rect x="13" y="8" width="1" height="1" fill="#FFFDF8" />
              {/* Question pixel badge */}
              <rect x="19" y="2" width="3" height="1" fill="var(--accent-attention)" />
              <rect x="21" y="3" width="1" height="1" fill="var(--accent-attention)" />
              <rect x="20" y="4" width="1" height="1" fill="var(--accent-attention)" />
              <rect x="20" y="6" width="1" height="1" fill="var(--accent-attention)" />
            </>
          )}

          {state === "Worried" && (
            <>
              {/* Concerned slanted brow + eye + sweat drop */}
              <rect x="12" y="8" width="1" height="1" fill="#23160D" />
              <rect x="13" y="7" width="2" height="1" fill="#23160D" />
              <rect x="13" y="9" width="2" height="1" fill="#23160D" />
              {/* Sweat drop */}
              <rect x="10" y="8" width="1" height="2" fill="#5BA4E6" />
              <rect x="10" y="10" width="1" height="1" fill="#8BC4F5" />
            </>
          )}

          {state === "Urgent" && (
            <>
              {/* Focused urgent eyes + alert pixel exclamation */}
              <rect x="13" y="8" width="2" height="2" fill="#23160D" />
              <rect x="12" y="7" width="3" height="1" fill="#23160D" />
              {/* Alert badge */}
              <rect x="19" y="2" width="2" height="3" fill="var(--accent-critical)" />
              <rect x="19" y="6" width="2" height="1" fill="var(--accent-critical)" />
            </>
          )}
        </svg>

        <span className={`capy-badge ${STATE_BADGE_CLASS[state]}`}>
          {state_label}
        </span>
      </div>

      <div className="capybara-copy">
        <p className="capybara-eyebrow">Capybara Companion</p>
        <h2 className="capybara-headline">{headline}</h2>
        <p className="capybara-message">{message}</p>
        <p className="capybara-reassurance">{reassurance}</p>
      </div>
    </section>
  );
};
