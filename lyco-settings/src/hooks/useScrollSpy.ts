import { useCallback, useEffect, useRef, useState } from "react";
import type { RefObject } from "react";
import type { SegmentId } from "../types";

const CLICK_SCROLL_LOCK_MS = 450;
const BOTTOM_THRESHOLD_PX = 8;
const ACTIVE_OFFSET_PX = 48;

export interface UseScrollSpyResult {
  activeSectionId: string | null;
  scrollToSection: (sectionId: string) => void;
}

/**
 * Tracks which `<section id="...">` inside `containerRef` is currently active as the user
 * scrolls, with:
 * - `requestAnimationFrame` throttling on scroll events
 * - bottom-of-container fix (`scrollTop + clientHeight >= scrollHeight - 8`)
 * - 450ms click-scroll lock to prevent intermediate flicker during smooth scrolling
 * - automatic `scrollTop = 0` reset whenever `activeSegment` changes
 */
export function useScrollSpy(
  containerRef: RefObject<HTMLElement | null>,
  sectionIds: readonly string[],
  activeSegment: SegmentId,
): UseScrollSpyResult {
  const [activeSectionId, setActiveSectionId] = useState<string | null>(
    sectionIds[0] ?? null,
  );

  const lockTimeoutRef = useRef<number | null>(null);
  const isLockedRef = useRef(false);
  const rafIdRef = useRef<number | null>(null);

  const clearLock = useCallback(() => {
    isLockedRef.current = false;
    if (lockTimeoutRef.current !== null) {
      window.clearTimeout(lockTimeoutRef.current);
      lockTimeoutRef.current = null;
    }
  }, []);

  // Reset scroll position and active section whenever the top-level segment changes.
  useEffect(() => {
    clearLock();
    const container = containerRef.current;
    if (container) {
      container.scrollTop = 0;
    }
    setActiveSectionId(sectionIds[0] ?? null);
  }, [activeSegment, clearLock, containerRef, sectionIds]);

  const computeActiveSection = useCallback(() => {
    const container = containerRef.current;
    if (!container || sectionIds.length === 0) {
      return;
    }

    // Bottom-of-scroll fix: activate the final section when scrolled to the bottom.
    if (
      container.scrollTop + container.clientHeight >=
      container.scrollHeight - BOTTOM_THRESHOLD_PX
    ) {
      const lastId = sectionIds[sectionIds.length - 1];
      setActiveSectionId((prev) => (prev === lastId ? prev : lastId));
      return;
    }

    const containerTop = container.getBoundingClientRect().top;
    let currentId = sectionIds[0];

    for (const id of sectionIds) {
      const el = document.getElementById(id);
      if (!el) continue;
      const relativeTop = el.getBoundingClientRect().top - containerTop;
      if (relativeTop <= ACTIVE_OFFSET_PX) {
        currentId = id;
      } else {
        break;
      }
    }

    setActiveSectionId((prev) => (prev === currentId ? prev : currentId));
  }, [containerRef, sectionIds]);

  useEffect(() => {
    const container = containerRef.current;
    if (!container || sectionIds.length === 0) {
      return;
    }

    const handleScroll = () => {
      if (isLockedRef.current) return;
      if (rafIdRef.current !== null) return;
      rafIdRef.current = window.requestAnimationFrame(() => {
        rafIdRef.current = null;
        if (!isLockedRef.current) {
          computeActiveSection();
        }
      });
    };

    container.addEventListener("scroll", handleScroll, { passive: true });
    return () => {
      container.removeEventListener("scroll", handleScroll);
      if (rafIdRef.current !== null) {
        window.cancelAnimationFrame(rafIdRef.current);
        rafIdRef.current = null;
      }
    };
  }, [computeActiveSection, containerRef, sectionIds]);

  useEffect(() => {
    return () => {
      clearLock();
    };
  }, [clearLock]);

  const scrollToSection = useCallback(
    (sectionId: string) => {
      setActiveSectionId(sectionId);
      clearLock();
      isLockedRef.current = true;

      const target = document.getElementById(sectionId);
      if (target) {
        target.scrollIntoView({ behavior: "smooth", block: "start" });
      }

      lockTimeoutRef.current = window.setTimeout(() => {
        isLockedRef.current = false;
        lockTimeoutRef.current = null;
      }, CLICK_SCROLL_LOCK_MS);
    },
    [clearLock],
  );

  return { activeSectionId, scrollToSection };
}
