<script lang="ts">
  // Full-bleed audience presentation stage supporting:
  //   • Inline SVG rendering (with per-layer namespaced `<defs>` IDs and
  //     defense-in-depth DOM sanitization) for crisp vector slides and direct
  //     `<g data-typst-label="...">` element animations
  //   • Inner `<g class="tw-anim-inner">` wrappers inside every labeled group so
  //     WAAPI CSS `transform` animations NEVER clobber Typst's SVG positioning
  //     `transform="translate(x, y)"` on the outer `<g>`
  //   • Pre-DOM visibility application on BOTH incoming and outgoing slide
  //     layers so unrevealed/exited elements never flash into view during
  //     forward or backward navigation
  //   • Cached per-step animation specs + seamless mid-flight WAAPI reversal
  //     for instant, race-free progressive build stepping
  //   • GPU-accelerated Web Animations API (WAAPI) slide-to-slide transitions
  //   • Keynote-style FLIP morphing ("Magic Move") measured before incoming
  //     transforms start, with outgoing morphed targets hidden to prevent ghosts

  import { onDestroy, tick, untrack } from "svelte";
  import {
    extensionsPresentationAnimate,
    extensionsPresentationTransition,
    getPageSvg,
  } from "#lib/ipc/commands.ts";
  import { buildPreviewUrl } from "#lib/preview-url.ts";
  import { logError } from "#lib/logger.ts";
  import { extensions } from "#lib/stores/extensions.svelte.ts";
  import {
    collectSlideTargetLabels,
    isTargetVisibleAtStep,
    planStepTransition,
  } from "#lib/extensions-helpers.ts";
  import { preview } from "#lib/stores/preview.svelte.ts";
  import type {
    AnimationTrack,
    ElementAnimationSpec,
    PresentationPlan,
    PreviewRenderer,
    SlideTransitionSpec,
  } from "#lib/types.ts";

  interface Props {
    pageIndex: number;
    fingerprint: string | null;
    pointerHidden: boolean;
    onPointerActivity: () => void;
    onLoaded?: (page: number, fp: string) => void;
    onError?: (page: number, fp: string) => void;
    /** Set false when a parent component (e.g. PresenterView) already owns
     *  refreshing the presentation plan for this window. */
    managePlan?: boolean;
  }

  let {
    pageIndex,
    fingerprint,
    pointerHidden,
    onPointerActivity,
    onLoaded,
    onError,
    managePlan = true,
  }: Props = $props();

  interface SlideLayer {
    key: number;
    page: number;
    step: number;
    fingerprint: string | null;
    renderer: PreviewRenderer;
    compileRev: number;
    svg: string | null;
    /** Pre-cloned SVG DOM used for outgoing slide layers so their exact
     *  departing step visibility is preserved with zero XML re-parsing and
     *  zero flash of unrevealed elements. */
    prebuiltSvg: SVGSVGElement | null;
  }

  interface ActiveNodeAnim {
    anim: Animation;
    page: number;
    step: number;
    reverse: boolean;
    visibleAfter: boolean;
  }

  const SVG_NS = "http://www.w3.org/2000/svg";

  let layerSeq = 0;
  let currentLayer = $state.raw<SlideLayer | null>(null);
  let outgoingLayer = $state.raw<SlideLayer | null>(null);
  let currentEl = $state<HTMLDivElement | null>(null);
  let outgoingEl = $state<HTMLDivElement | null>(null);

  let loadGen = 0;
  let stepGen = 0;
  let lastPage: number | null = null;
  let lastStep = 0;

  // Track outgoing and incoming stage animations separately so we never cancel
  // `outgoingEl`'s fill before Svelte removes `outgoingEl` from the DOM.
  let currentStageAnimations: Animation[] = [];
  let outgoingStageAnimations: Animation[] = [];
  let nodeAnimations = new WeakMap<Element, ActiveNodeAnim>();

  // Pure-functional `animate_element` cache keyed by `page:step`, invalidated
  // whenever the compiled document revision or presentation plan changes.
  let animCachePlanRef: PresentationPlan | null = null;
  let animCacheCompileRev = -1;
  let animSpecCache: Record<string, ElementAnimationSpec[]> = Object.create(null);

  const prefersReducedMotion = () =>
    typeof window !== "undefined" &&
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

  function clearAnimSpecCache() {
    animSpecCache = Object.create(null);
  }

  function ensureAnimCacheFresh() {
    const plan = untrack(() => extensions.presentationPlan);
    const rev = untrack(() => preview.lastCompileRevision);
    if (plan !== animCachePlanRef || rev !== animCacheCompileRev) {
      animCachePlanRef = plan;
      animCacheCompileRev = rev;
      clearAnimSpecCache();
    }
  }

  async function getElementAnimations(
    page: number,
    step: number,
  ): Promise<ElementAnimationSpec[] | null> {
    ensureAnimCacheFresh();
    const cacheKey = `${page}:${step}`;
    const cached = animSpecCache[cacheKey];
    if (cached !== undefined) return cached;

    const revAtStart = animCacheCompileRev;
    const planAtStart = animCachePlanRef;
    const res = await extensionsPresentationAnimate(page, step);
    if (res.isErr()) {
      logError("presentation-stage: animate_element failed:", res.error);
      return null;
    }
    // Only populate the cache if no compile or plan refresh invalidated it in flight.
    if (animCacheCompileRev === revAtStart && animCachePlanRef === planAtStart) {
      animSpecCache[cacheKey] = res.value;
    }
    return res.value;
  }

  /** Defense-in-depth SVG sanitizer: strip active/scriptable nodes and
   *  event-handler attributes before mounting into the live Tauri WebView DOM. */
  function sanitizeSvgTree(root: Element) {
    for (const bad of root.querySelectorAll("script, foreignObject, iframe, object, embed")) {
      bad.remove();
    }
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
    let node: Element | null = root;
    while (node) {
      const attrs = node.attributes;
      for (let i = attrs.length - 1; i >= 0; i--) {
        const attr = attrs[i]!;
        const name = attr.name.toLowerCase();
        if (
          name.startsWith("on") ||
          ((name === "href" || name === "xlink:href") && /^\s*javascript:/i.test(attr.value))
        ) {
          node.removeAttribute(attr.name);
        }
      }
      node = walker.nextNode() as Element | null;
    }
  }

  function wrapLabeledGroups(root: Element) {
    for (const labeled of root.querySelectorAll("[data-typst-label]")) {
      if (labeled.querySelector(":scope > .tw-anim-inner")) continue;
      const inner = document.createElementNS(SVG_NS, "g");
      inner.setAttribute("class", "tw-anim-inner");
      while (labeled.firstChild) {
        inner.appendChild(labeled.firstChild);
      }
      labeled.appendChild(inner);
    }
  }

  function cancelAnimList(list: Animation[]) {
    for (const anim of list) {
      try {
        anim.cancel();
      } catch {
        // Ignore already-finished animations.
      }
    }
    list.length = 0;
  }

  function cancelAllStageAnimations() {
    cancelAnimList(currentStageAnimations);
    cancelAnimList(outgoingStageAnimations);
  }

  function cancelNodeAnimation(el: Element) {
    const prev = nodeAnimations.get(el);
    if (!prev) return;
    nodeAnimations.delete(el);
    try {
      prev.anim.cancel();
    } catch {
      // Ignore already-finished animations.
    }
  }

  function runStageTrack(
    el: Element,
    track: AnimationTrack,
    bucket: Animation[],
  ): Animation | null {
    if (prefersReducedMotion()) return null;
    try {
      const anim = el.animate(track.keyframes as Keyframe[], {
        duration: track.duration_ms,
        delay: track.delay_ms,
        easing: track.easing,
        fill: track.fill,
      });
      bucket.push(anim);
      return anim;
    } catch (err) {
      logError("presentation-stage: WAAPI stage animate failed:", err);
      return null;
    }
  }

  /** Return the inner animation wrapper `<g class="tw-anim-inner">` for each
   *  matching `[data-typst-label="..."]` group so Typst's layout transform on
   *  the outer `<g>` is never touched. */
  function findAnimTargets(root: Element | null, label: string): SVGElement[] {
    if (!root) return [];
    const escaped =
      typeof CSS !== "undefined" && typeof CSS.escape === "function"
        ? CSS.escape(label)
        : label.replaceAll('"', '\\"');
    const out: SVGElement[] = [];
    for (const labeled of root.querySelectorAll(`[data-typst-label="${escaped}"]`)) {
      const inner = labeled.querySelector(":scope > .tw-anim-inner");
      if (inner instanceof SVGElement) {
        out.push(inner);
      } else if (labeled instanceof SVGElement) {
        out.push(labeled);
      }
    }
    return out;
  }

  function isNodeCurrentlyVisible(node: SVGElement): boolean {
    if (node.style.visibility === "hidden" || node.style.opacity === "0") {
      return false;
    }
    return true;
  }

  function setNodeVisible(node: SVGElement, visible: boolean) {
    if (visible) {
      node.style.visibility = "visible";
      node.style.opacity = "1";
    } else {
      node.style.opacity = "0";
      node.style.visibility = "hidden";
    }
  }

  /** Apply exact step visibility to a slide SVG root (detached or live),
   *  cancelling any stale element animations. */
  function applyVisibilityForStep(root: Element | null, page: number, step: number) {
    if (!root) return;
    const entry = extensions.slideEntry(page);
    if (!entry) return;
    for (const lbl of collectSlideTargetLabels(entry)) {
      const visible = isTargetVisibleAtStep(entry, lbl, step);
      for (const node of findAnimTargets(root, lbl)) {
        cancelNodeAnimation(node);
        setNodeVisible(node, visible);
      }
    }
  }

  /** Reconcile visibility of every target on `root` (except `excludeTargets`)
   *  without snapping elements that are already smoothly animating toward their
   *  desired final visibility. */
  function reconcileVisibilityForStep(
    root: Element | null,
    page: number,
    step: number,
    excludeTargets?: Readonly<Record<string, true>>,
  ) {
    if (!root) return;
    const entry = extensions.slideEntry(page);
    if (!entry) return;
    for (const lbl of collectSlideTargetLabels(entry)) {
      if (excludeTargets && Object.hasOwn(excludeTargets, lbl)) continue;
      const desiredVisible = isTargetVisibleAtStep(entry, lbl, step);
      for (const node of findAnimTargets(root, lbl)) {
        const active = nodeAnimations.get(node);
        if (active) {
          if (active.visibleAfter === desiredVisible && active.anim.playState === "running") {
            continue;
          }
          cancelNodeAnimation(node);
        }
        setNodeVisible(node, desiredVisible);
      }
    }
  }

  /** Mount trusted Typst-compiled SVG strictly via XML DOMParser (`image/svg+xml`).
   *
   *  Crucial details:
   *  1. `typst-svg` places both `transform="translate(x, y)"` and
   *     `data-typst-label="..."` on the same `<g>`. Wrapping its children in
   *     `<g class="tw-anim-inner">` preserves Typst's exact layout position while
   *     giving WAAPI a clean local-origin target.
   *  2. Initial step visibility is applied to the DETACHED SVG tree BEFORE
   *     `host.replaceChildren(...)` inserts it into the live DOM (wrapped in
   *     `untrack` so later plan refreshes never re-mount the SVG). Neither the
   *     incoming nor the outgoing layer can ever flash an unrevealed element. */
  function mountSvg(layer: SlideLayer) {
    return (host: HTMLElement) => {
      let svgEl: SVGSVGElement | null = null;
      if (layer.prebuiltSvg) {
        svgEl = layer.prebuiltSvg;
      } else if (layer.svg) {
        const parsed = new DOMParser().parseFromString(layer.svg, "image/svg+xml");
        const root = parsed.documentElement;
        if (root && root.nodeName.toLowerCase() === "svg") {
          const imported = document.importNode(root, true);
          if (imported instanceof SVGSVGElement) {
            sanitizeSvgTree(imported);
            wrapLabeledGroups(imported);
            svgEl = imported;
          }
        }
      }

      if (svgEl) {
        untrack(() => applyVisibilityForStep(svgEl, layer.page, layer.step));
        host.replaceChildren(svgEl);
      } else {
        host.replaceChildren();
      }
      return () => {
        host.replaceChildren();
      };
    };
  }

  /** Clone the live outgoing `<svg>` (already parsed, sanitized, and wrapped)
   *  and stamp its exact departing step visibility so the outgoing slide exits
   *  with ZERO re-parsing and ZERO flash of unrevealed future elements. */
  function captureOutgoingSvg(
    liveRoot: Element | null,
    page: number,
    step: number,
  ): SVGSVGElement | null {
    if (!liveRoot) return null;
    const liveSvg = liveRoot.querySelector("svg");
    if (!(liveSvg instanceof SVGSVGElement)) return null;
    const cloned = liveSvg.cloneNode(true);
    if (!(cloned instanceof SVGSVGElement)) return null;
    applyVisibilityForStep(cloned, page, step);
    return cloned;
  }

  function snapshotMorphRects(
    root: Element | null,
    labels: readonly string[],
  ): Record<string, DOMRect> {
    const rects: Record<string, DOMRect> = {};
    if (!root) return rects;
    for (const lbl of labels) {
      const node = findAnimTargets(root, lbl)[0];
      if (!node || !isNodeCurrentlyVisible(node)) continue;
      rects[lbl] = node.getBoundingClientRect();
    }
    return rects;
  }

  interface MorphPlanItem {
    node: SVGElement;
    dx: number;
    dy: number;
    sx: number;
    sy: number;
  }

  /** Measure FLIP morph deltas BEFORE any incoming slide transition transform
   *  starts, so `newRect` reflects each element's true resting layout position. */
  function computeMorphPlan(
    incomingRoot: Element | null,
    prevRects: Record<string, DOMRect>,
  ): MorphPlanItem[] {
    const entries = Object.entries(prevRects);
    if (!incomingRoot || entries.length === 0 || prefersReducedMotion()) return [];

    const svgEl = incomingRoot.querySelector("svg");
    if (!(svgEl instanceof SVGSVGElement)) return [];
    const svgRect = svgEl.getBoundingClientRect();
    const vb = svgEl.viewBox.baseVal;
    if (svgRect.width === 0 || svgRect.height === 0 || vb.width === 0 || vb.height === 0) {
      return [];
    }
    const fallbackPxPerUnit = Math.min(svgRect.width / vb.width, svgRect.height / vb.height);
    if (fallbackPxPerUnit <= 0) return [];

    const plan: MorphPlanItem[] = [];
    for (const [lbl, oldRect] of entries) {
      const node = findAnimTargets(incomingRoot, lbl)[0];
      if (!node || !isNodeCurrentlyVisible(node)) continue;
      const newRect = node.getBoundingClientRect();
      if (newRect.width === 0 || newRect.height === 0) continue;

      // Prefer the element's own Screen CTM so nested transforms/scales map accurately.
      const sdx = oldRect.left - newRect.left;
      const sdy = oldRect.top - newRect.top;
      const ctm = (node as unknown as SVGGraphicsElement).getScreenCTM?.();
      const det = ctm ? ctm.a * ctm.d - ctm.b * ctm.c : 0;
      let dx: number;
      let dy: number;
      if (ctm && Math.abs(det) > 1e-6) {
        const inv = ctm.inverse();
        dx = inv.a * sdx + inv.c * sdy;
        dy = inv.b * sdx + inv.d * sdy;
      } else {
        dx = sdx / fallbackPxPerUnit;
        dy = sdy / fallbackPxPerUnit;
      }

      const sx = oldRect.width / newRect.width;
      const sy = oldRect.height / newRect.height;
      if (
        Math.abs(dx) < 0.5 &&
        Math.abs(dy) < 0.5 &&
        Math.abs(sx - 1) < 0.01 &&
        Math.abs(sy - 1) < 0.01
      ) {
        continue;
      }
      plan.push({ node, dx, dy, sx, sy });
    }
    return plan;
  }

  function playMorphPlan(
    plan: MorphPlanItem[],
    spec: SlideTransitionSpec,
    outgoingRoot: Element | null,
    morphLabels: readonly string[],
  ) {
    if (plan.length === 0 || prefersReducedMotion()) return;

    // Hide morphed elements on the outgoing layer so you don't see a duplicate
    // ghost sliding/fading away while the incoming copy glides into place.
    if (outgoingRoot) {
      for (const lbl of morphLabels) {
        for (const outNode of findAnimTargets(outgoingRoot, lbl)) {
          outNode.style.visibility = "hidden";
        }
      }
    }

    for (const { node, dx, dy, sx, sy } of plan) {
      cancelNodeAnimation(node);
      try {
        const anim = node.animate(
          [
            {
              transformOrigin: "0 0",
              transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`,
            },
            {
              transformOrigin: "0 0",
              transform: "translate(0px, 0px) scale(1, 1)",
            },
          ],
          {
            duration: spec.morph_duration_ms,
            easing: spec.morph_easing,
            fill: "none",
          },
        );
        const record: ActiveNodeAnim = {
          anim,
          page: -1,
          step: -1,
          reverse: false,
          visibleAfter: true,
        };
        nodeAnimations.set(node, record);
        void anim.finished
          .catch(() => {})
          .finally(() => {
            if (nodeAnimations.get(node) === record) nodeAnimations.delete(node);
          });
      } catch (err) {
        logError("presentation-stage: morph animate failed:", err);
      }
    }
  }

  function playElementAnimationItems(
    root: Element,
    page: number,
    animStep: number,
    settleStep: number,
    reverse: boolean,
    items: readonly ElementAnimationSpec[],
  ) {
    const reduced = prefersReducedMotion();
    const entry = extensions.slideEntry(page);
    for (const item of items) {
      const visibleAfter =
        animStep === 0 && !reverse
          ? item.mode !== "exit"
          : isTargetVisibleAtStep(entry, item.target, settleStep);
      for (const node of findAnimTargets(root, item.target)) {
        if (reduced) {
          cancelNodeAnimation(node);
          setNodeVisible(node, visibleAfter);
          continue;
        }

        // Seamless mid-flight reversal: if the user rapidly reverses the exact
        // same step while its WAAPI animation is still running, invert playback
        // from its current frame instead of snapping to the endpoint first.
        const existing = nodeAnimations.get(node);
        if (
          existing &&
          existing.page === page &&
          existing.step === animStep &&
          existing.reverse !== reverse &&
          existing.anim.playState === "running"
        ) {
          try {
            existing.reverse = reverse;
            existing.visibleAfter = visibleAfter;
            existing.anim.reverse();
            continue;
          } catch {
            // Fall through to fresh animation if reversal isn't supported.
          }
        }

        cancelNodeAnimation(node);
        setNodeVisible(node, true);
        try {
          const anim = node.animate(item.track.keyframes as Keyframe[], {
            duration: reverse
              ? Math.max(120, Math.round(item.track.duration_ms * 0.75))
              : item.track.duration_ms,
            delay: reverse ? 0 : item.track.delay_ms,
            easing: item.track.easing,
            direction: reverse ? "reverse" : "normal",
            fill: "both",
          });
          const record: ActiveNodeAnim = {
            anim,
            page,
            step: animStep,
            reverse,
            visibleAfter,
          };
          nodeAnimations.set(node, record);
          void anim.finished
            .then(() => {
              if (nodeAnimations.get(node) === record) {
                setNodeVisible(node, record.visibleAfter);
                nodeAnimations.delete(node);
                anim.cancel();
              }
            })
            .catch(() => {});
        } catch (err) {
          logError("presentation-stage: WAAPI element animate failed:", err);
          setNodeVisible(node, visibleAfter);
        }
      }
    }
  }

  async function loadAndTransition(
    nextPage: number,
    nextFp: string | null,
    renderer: PreviewRenderer,
    compileRev: number,
  ) {
    const prevLayer = untrack(() => currentLayer);
    if (
      prevLayer &&
      prevLayer.page === nextPage &&
      prevLayer.fingerprint === nextFp &&
      prevLayer.renderer === renderer &&
      prevLayer.compileRev === compileRev &&
      (renderer !== "svg" || prevLayer.svg !== null)
    ) {
      return;
    }

    const gen = ++loadGen;
    const myStepGen = ++stepGen;
    const prevPage = lastPage;
    const isSlideChange = prevPage !== null && prevPage !== nextPage;
    const isInitialMount = prevPage === null;
    const direction: "next" | "prev" =
      prevPage !== null && nextPage < prevPage ? "prev" : "next";

    const nextKey = ++layerSeq;

    // Only play automatic `step: 0` on-enter animations when entering a slide
    // forward or on initial mount — NEVER when stepping backward onto a slide
    // or during a live recompile on the current slide.
    const targetStepBeforeFetch = untrack(() => extensions.stepForPage(nextPage));
    const shouldFetchEnterAnims =
      renderer === "svg" &&
      !prefersReducedMotion() &&
      (isInitialMount || (isSlideChange && direction === "next")) &&
      targetStepBeforeFetch === 0 &&
      Boolean(untrack(() => extensions.slideEntry(nextPage)?.has_enter_animations));

    // Fetch inline SVG (with unique per-layer `<defs>` ID prefix), slide
    // transition spec, and any `step: 0` on-enter element animations concurrently
    // so everything is ready BEFORE the new layer enters the DOM (zero flash!).
    const svgPromise: Promise<string | null> =
      renderer === "svg"
        ? (async () => {
            const res = await getPageSvg(nextPage, `tws${nextKey}-`);
            return res.isOk() ? res.value.svg : null;
          })()
        : Promise.resolve(null);

    const transitionPromise: Promise<SlideTransitionSpec | null> =
      isSlideChange && untrack(() => extensions.hasPresentationHook)
        ? (async () => {
            const res = await extensionsPresentationTransition(prevPage, nextPage, direction);
            return res.isOk() ? res.value : null;
          })()
        : Promise.resolve(null);

    const enterAnimsPromise: Promise<ElementAnimationSpec[] | null> = shouldFetchEnterAnims
      ? getElementAnimations(nextPage, 0)
      : Promise.resolve(null);

    const [svg, transitionSpec, enterAnims] = await Promise.all([
      svgPromise,
      transitionPromise,
      enterAnimsPromise,
    ]);
    if (gen !== loadGen) return;

    const prevStep = lastStep;
    const currentStepNow = untrack(() => extensions.stepForPage(nextPage));

    const morphRects: Record<string, DOMRect> =
      isSlideChange && transitionSpec && transitionSpec.morph_labels.length > 0
        ? snapshotMorphRects(currentEl, transitionSpec.morph_labels)
        : {};

    const outgoingSnapshotSvg =
      isSlideChange &&
      prevLayer &&
      transitionSpec &&
      !prefersReducedMotion() &&
      renderer === "svg"
        ? captureOutgoingSvg(currentEl, prevPage, prevStep)
        : null;

    cancelAllStageAnimations();

    if (isSlideChange && prevLayer && transitionSpec && !prefersReducedMotion()) {
      outgoingLayer = {
        ...prevLayer,
        step: prevStep,
        prebuiltSvg: outgoingSnapshotSvg,
      };
    } else {
      outgoingLayer = null;
    }

    currentLayer = {
      key: isSlideChange || !prevLayer ? nextKey : prevLayer.key,
      page: nextPage,
      step: currentStepNow,
      fingerprint: nextFp,
      renderer,
      compileRev,
      svg,
      prebuiltSvg: null,
    };
    lastPage = nextPage;
    lastStep = currentStepNow;

    await tick();
    if (gen !== loadGen) return;

    if (isSlideChange && transitionSpec && !prefersReducedMotion()) {
      // Measure morph target positions BEFORE starting any `incoming` slide
      // transform so FLIP deltas aren't skewed by an off-screen start frame.
      const morphPlan =
        renderer === "svg" && Object.keys(morphRects).length > 0
          ? computeMorphPlan(currentEl, morphRects)
          : [];
      const hasActiveMorph = morphPlan.length > 0;

      // When Magic Move morphs are active, use pure opacity cross-fade on the
      // slide containers so morphed children glide directly from their old
      // screen rect to their new rect without fighting a container translateX.
      const outgoingTrack: AnimationTrack | null = hasActiveMorph
        ? {
            duration_ms: transitionSpec.morph_duration_ms,
            delay_ms: 0,
            easing: transitionSpec.morph_easing,
            fill: "both",
            keyframes: [{ opacity: 1 }, { opacity: 0 }],
          }
        : transitionSpec.outgoing;
      const incomingTrack: AnimationTrack | null = hasActiveMorph
        ? {
            duration_ms: transitionSpec.morph_duration_ms,
            delay_ms: 0,
            easing: transitionSpec.morph_easing,
            fill: "both",
            keyframes: [{ opacity: 0 }, { opacity: 1 }],
          }
        : transitionSpec.incoming;

      const promises: Promise<unknown>[] = [];
      if (outgoingEl && outgoingTrack) {
        const anim = runStageTrack(outgoingEl, outgoingTrack, outgoingStageAnimations);
        if (anim) promises.push(anim.finished.catch(() => {}));
      }
      if (currentEl && incomingTrack) {
        const anim = runStageTrack(currentEl, incomingTrack, currentStageAnimations);
        if (anim) promises.push(anim.finished.catch(() => {}));
      }
      if (hasActiveMorph) {
        playMorphPlan(morphPlan, transitionSpec, outgoingEl, transitionSpec.morph_labels);
      }

      if (promises.length > 0) {
        void Promise.all(promises).then(async () => {
          if (gen !== loadGen) return;
          // Unmount `outgoingEl` FIRST while `outgoingStageAnimations` still
          // hold its final `fill: "both"` frame so it can never snap back for
          // a single frame before removal.
          outgoingLayer = null;
          await tick();
          if (gen !== loadGen) return;
          cancelAllStageAnimations();
        });
      } else {
        outgoingLayer = null;
      }
    }

    if (
      renderer === "svg" &&
      currentEl &&
      currentStepNow === 0 &&
      myStepGen === stepGen &&
      enterAnims &&
      enterAnims.length > 0
    ) {
      playElementAnimationItems(currentEl, nextPage, 0, 0, false, enterAnims);
    }
  }

  async function applyStepChange(page: number, fromStep: number, nextStep: number) {
    if (preview.effectiveRenderer !== "svg" || !currentEl) return;
    const plan = planStepTransition(fromStep, nextStep);
    if (plan.kind === "none") return;

    const myGen = ++stepGen;
    if (plan.kind === "snap") {
      applyVisibilityForStep(currentEl, page, nextStep);
      return;
    }

    const { animStep, reverse } = plan;
    const entry = extensions.slideEntry(page);
    const animStepTargets: Record<string, true> = Object.create(null);
    for (const t of entry?.step_targets ?? []) {
      if (t.step === animStep) animStepTargets[t.target] = true;
    }

    // Reconcile every OTHER target on the slide immediately so rapid stepping
    // or previously-aborted IPC calls can never leave a skipped element stuck
    // visible or stuck hidden.
    reconcileVisibilityForStep(currentEl, page, nextStep, animStepTargets);

    const items = await getElementAnimations(page, animStep);
    if (myGen !== stepGen || !currentEl || lastPage !== page) return;
    if (!items || items.length === 0) {
      reconcileVisibilityForStep(currentEl, page, nextStep);
      return;
    }

    const animatedLabels: Record<string, true> = Object.create(null);
    for (const item of items) {
      animatedLabels[item.target] = true;
    }
    reconcileVisibilityForStep(currentEl, page, nextStep, animatedLabels);
    playElementAnimationItems(currentEl, page, animStep, nextStep, reverse, items);
  }

  // Refresh the presentation plan whenever the compiled document updates while presenting.
  $effect(() => {
    if (!managePlan) return;
    void preview.lastCompileRevision;
    void extensions.hasPresentationHook;
    void extensions.refreshPresentationPlan();
  });

  // React to slide, compile revision, fingerprint, or renderer changes.
  $effect(() => {
    const p = pageIndex;
    const fp = fingerprint;
    const renderer = preview.effectiveRenderer;
    const rev = preview.lastCompileRevision;
    void loadAndTransition(p, fp, renderer, rev);
  });

  // When the presentation plan arrives or updates after the current slide is
  // already mounted (e.g. renderer was already SVG on entry), reconcile target
  // visibility in place without re-fetching or re-mounting the SVG.
  $effect(() => {
    const plan = extensions.presentationPlan;
    const el = currentEl;
    if (!plan || !el || preview.effectiveRenderer !== "svg" || lastPage === null) return;
    untrack(() => reconcileVisibilityForStep(el, lastPage!, lastStep));
  });

  // React to element animation step advances/reversals on the active slide.
  // Explicitly checks `pos.page === p` so cross-window step updates destined
  // for a different slide NEVER animate elements on the departing slide.
  $effect(() => {
    const pos = extensions.slidePosition;
    const p = pageIndex;
    if (pos.page !== p || lastPage !== p || pos.step === lastStep) return;
    const prev = lastStep;
    lastStep = pos.step;
    void applyStepChange(p, prev, pos.step);
  });

  onDestroy(() => {
    loadGen++;
    stepGen++;
    cancelAllStageAnimations();
    clearAnimSpecCache();
    if (!preview.presenting && !preview.presentationMode) {
      extensions.clearPresentationOverride();
    }
  });
</script>

{#snippet slideMedia(layer: SlideLayer, interactive: boolean)}
  {#if layer.prebuiltSvg || layer.svg}
    <div
      class="slide-svg-stage flex h-full w-full items-center justify-center"
      {@attach mountSvg(layer)}
    ></div>
  {:else if layer.fingerprint}
    <img
      src={buildPreviewUrl(layer.fingerprint, preview.effectiveRenderer)}
      alt={interactive ? `Page ${layer.page + 1}` : ""}
      draggable="false"
      class="block h-full w-full object-contain"
      onload={interactive ? () => onLoaded?.(layer.page, layer.fingerprint!) : undefined}
      onerror={interactive ? () => onError?.(layer.page, layer.fingerprint!) : undefined}
    />
  {/if}
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class={[
    "relative flex h-full w-full flex-1 items-center justify-center overflow-hidden bg-black",
    pointerHidden && "cursor-none",
  ]}
  onmousemove={onPointerActivity}
>
  <!-- Keep slide layers mounted during blackout so un-blacking preserves the
       inline SVG DOM and exact progressive-reveal animation state. Both layers
       use identical `absolute inset-0` geometry and unique keys so slide swaps
       never reflow or carry over residual WAAPI state. -->
  {#if outgoingLayer}
    {#key outgoingLayer.key}
      <div
        bind:this={outgoingEl}
        class={[
          "pointer-events-none absolute inset-0 z-0 flex items-center justify-center",
          preview.blackout && "invisible",
        ]}
        aria-hidden="true"
      >
        {@render slideMedia(outgoingLayer, false)}
      </div>
    {/key}
  {/if}

  {#if currentLayer}
    {#key currentLayer.key}
      <div
        bind:this={currentEl}
        class={[
          "absolute inset-0 z-10 flex items-center justify-center",
          preview.blackout && "invisible",
        ]}
        aria-hidden={preview.blackout}
      >
        {@render slideMedia(currentLayer, true)}
      </div>
    {/key}
  {/if}
</div>

<style>
  /* Make inline Typst SVGs fill the 16:9 / projector stage while preserving
     their exact aspect ratio (mirrors `object-contain` for `<img>`). */
  .slide-svg-stage :global(svg) {
    width: 100%;
    height: 100%;
    max-width: 100%;
    max-height: 100%;
    display: block;
  }

  /* Scale/rotate element animations around each element's own bounding box
     center rather than the slide's (0, 0) top-left corner. */
  .slide-svg-stage :global(.tw-anim-inner) {
    transform-box: fill-box;
    transform-origin: center;
  }
</style>
