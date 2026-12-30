// Thin 60fps WebView viewport & callout drag controller for CodeCard Studio.
//
// Invariants:
// - Pan, wheel-zoom, and callout drag preview run exclusively via
//   `setPointerCapture` + `requestAnimationFrame` + CSS/SVG transforms with
//   ZERO per-frame Rust IPC.
// - Rust receives only discrete commit messages on `pointerup`, wheel settle,
//   click selection, or `contextmenu`.
// - Strictly CSP-compliant (zero dynamic code evaluation).

export async function run(dioxus) {
  const init = await dioxus.recv();
  if (!init || init.type !== "init") return;

  const stage = document.querySelector(`[data-studio-stage="${init.stage_id}"]`);
  if (!stage) return;
  const transformEl = stage.querySelector("[data-studio-transform]");
  if (!transformEl) return;

  if (typeof stage.__codecardViewportCleanup === "function") {
    stage.__codecardViewportCleanup();
  }

  const MIN_ZOOM = 0.15;
  const MAX_ZOOM = 4.0;
  const CLICK_THRESHOLD_PX = 3.0;
  const WHEEL_COMMIT_MS = 180;
  const RESIZE_DEBOUNCE_MS = 100;
  const SHIFT_GRID_STEP = 8.0;

  let camera = {
    zoom: clamp(Number(init.camera?.zoom) || 1.0, MIN_ZOOM, MAX_ZOOM),
    pan_x: Number(init.camera?.pan_x) || 0.0,
    pan_y: Number(init.camera?.pan_y) || 0.0,
  };
  let gridStep = Number.isFinite(Number(init.grid_step)) ? Number(init.grid_step) : 1.0;
  let selectedEntity = { kind: null, id: null };

  // Active pointer interaction:
  //   { mode: "pan", pointerId, startClientX, startClientY, startPanX, startPanY, moved }
  // | { mode: "callout", pointerId, el, kind, id, startClientX, startClientY, dx, dy, moved }
  let active = null;
  let rafId = null;
  let wheelTimer = null;
  let resizeTimer = null;
  let spaceHeld = false;
  let stopped = false;

  function clamp(v, lo, hi) {
    return Math.min(Math.max(v, lo), hi);
  }

  function snapDelta(delta, step) {
    const s = step > 1 ? step : 1;
    return Math.round(delta / s) * s;
  }

  function applyCameraTransform() {
    transformEl.style.transform =
      `matrix(${camera.zoom.toFixed(4)}, 0, 0, ${camera.zoom.toFixed(4)}, ${camera.pan_x.toFixed(2)}, ${camera.pan_y.toFixed(2)})`;
  }

  function applySelectionHighlight() {
    const svg = transformEl.querySelector("svg");
    if (!svg || typeof svg.querySelectorAll !== "function") return;
    const callouts = svg.querySelectorAll(".codecard-callout");
    for (const el of callouts) {
      const k = el.getAttribute("data-entity-kind");
      const id = el.getAttribute("data-entity-id");
      if (selectedEntity.kind && k === selectedEntity.kind && id === selectedEntity.id) {
        el.setAttribute("data-selected", "true");
      } else {
        el.removeAttribute("data-selected");
      }
    }
  }

  function scheduleRender() {
    if (rafId !== null || stopped) return;
    rafId = window.requestAnimationFrame(() => {
      rafId = null;
      if (stopped) return;
      applyCameraTransform();
      if (active && active.mode === "callout" && active.el) {
        active.el.setAttribute("transform", `translate(${active.dx.toFixed(1)}, ${active.dy.toFixed(1)})`);
      }
    });
  }

  function emit(msg) {
    if (!stopped) {
      dioxus.send(msg);
    }
  }

  function emitStageSize() {
    if (typeof stage.getBoundingClientRect !== "function") return;
    const rect = stage.getBoundingClientRect();
    if (rect && rect.width > 0 && rect.height > 0) {
      emit({
        type: "stage_resize",
        width: Math.round(rect.width),
        height: Math.round(rect.height),
      });
    }
  }

  function cancelActiveInteraction() {
    if (!active) return;
    const cur = active;
    active = null;
    if (cur.mode === "callout" && cur.el) {
      cur.el.removeAttribute("transform");
    }
    if (
      typeof stage.hasPointerCapture === "function" &&
      stage.hasPointerCapture(cur.pointerId) &&
      typeof stage.releasePointerCapture === "function"
    ) {
      try {
        stage.releasePointerCapture(cur.pointerId);
      } catch (_) {}
    }
  }

  function findCalloutTarget(target) {
    if (!target || typeof target.closest !== "function") return null;
    return target.closest(".codecard-callout[data-entity-kind][data-entity-id]");
  }

  function isInteractiveControlTarget(target) {
    if (!target || typeof target.closest !== "function") return false;
    return Boolean(
      target.closest(
        '[data-studio-viewport-ignore], [data-testid="studio-viewport-toolbar"], .studio-stage-toolbar, button, input, select, textarea, a'
      )
    );
  }

  function onPointerDown(e) {
    if (stopped) return;
    if (isInteractiveControlTarget(e.target)) return;
    // Ignore secondary button here; handled by contextmenu.
    if (e.button === 2) return;

    const calloutEl = !spaceHeld && e.button === 0 ? findCalloutTarget(e.target) : null;
    if (calloutEl) {
      const kind = calloutEl.getAttribute("data-entity-kind");
      const id = calloutEl.getAttribute("data-entity-id");
      if (kind && id) {
        active = {
          mode: "callout",
          pointerId: e.pointerId,
          el: calloutEl,
          kind,
          id,
          startClientX: e.clientX,
          startClientY: e.clientY,
          dx: 0,
          dy: 0,
          moved: false,
        };
        if (typeof stage.setPointerCapture === "function") {
          try {
            stage.setPointerCapture(e.pointerId);
          } catch (_) {}
        }
        if (typeof e.preventDefault === "function") e.preventDefault();
        return;
      }
    }

    // Pan with primary drag on background, middle button, or Space+drag.
    if (e.button === 0 || e.button === 1) {
      active = {
        mode: "pan",
        pointerId: e.pointerId,
        startClientX: e.clientX,
        startClientY: e.clientY,
        startPanX: camera.pan_x,
        startPanY: camera.pan_y,
        moved: false,
      };
      if (typeof stage.setPointerCapture === "function") {
        try {
          stage.setPointerCapture(e.pointerId);
        } catch (_) {}
      }
      if (typeof e.preventDefault === "function") e.preventDefault();
    }
  }

  function onPointerMove(e) {
    if (stopped || !active || e.pointerId !== active.pointerId) return;
    const rawDx = e.clientX - active.startClientX;
    const rawDy = e.clientY - active.startClientY;
    if (!active.moved && Math.hypot(rawDx, rawDy) >= CLICK_THRESHOLD_PX) {
      active.moved = true;
    }

    if (active.mode === "pan") {
      camera.pan_x = active.startPanX + rawDx;
      camera.pan_y = active.startPanY + rawDy;
      scheduleRender();
    } else if (active.mode === "callout" && active.moved) {
      const step = e.shiftKey ? SHIFT_GRID_STEP : gridStep;
      active.dx = snapDelta(rawDx / camera.zoom, step);
      active.dy = snapDelta(rawDy / camera.zoom, step);
      scheduleRender();
    }
  }

  function onPointerUp(e) {
    if (stopped || !active || e.pointerId !== active.pointerId) return;
    const cur = active;
    active = null;
    if (
      typeof stage.hasPointerCapture === "function" &&
      stage.hasPointerCapture(cur.pointerId) &&
      typeof stage.releasePointerCapture === "function"
    ) {
      try {
        stage.releasePointerCapture(cur.pointerId);
      } catch (_) {}
    }

    if (cur.mode === "pan") {
      applyCameraTransform();
      if (cur.moved) {
        emit({
          type: "camera_commit",
          zoom: Number(camera.zoom.toFixed(4)),
          pan_x: Number(camera.pan_x.toFixed(2)),
          pan_y: Number(camera.pan_y.toFixed(2)),
        });
      } else {
        selectedEntity = { kind: null, id: null };
        applySelectionHighlight();
        emit({ type: "clear_selection" });
      }
    } else if (cur.mode === "callout") {
      selectedEntity = { kind: cur.kind, id: cur.id };
      applySelectionHighlight();
      if (cur.moved && (cur.dx !== 0 || cur.dy !== 0)) {
        emit({
          type: "callout_move",
          entity_kind: cur.kind,
          entity_id: cur.id,
          dx: cur.dx,
          dy: cur.dy,
        });
      } else {
        if (cur.el) cur.el.removeAttribute("transform");
        emit({
          type: "select_callout",
          entity_kind: cur.kind,
          entity_id: cur.id,
        });
      }
    }
  }

  function onLostPointerCapture(e) {
    if (!active || e.pointerId !== active.pointerId) return;
    cancelActiveInteraction();
  }

  function onWheel(e) {
    if (stopped) return;
    if (isInteractiveControlTarget(e.target)) return;
    if (typeof e.preventDefault === "function") e.preventDefault();
    const rect = typeof stage.getBoundingClientRect === "function"
      ? stage.getBoundingClientRect()
      : { left: 0, top: 0 };
    const cx = e.clientX - rect.left;
    const cy = e.clientY - rect.top;

    if (e.ctrlKey || e.metaKey || Math.abs(e.deltaY) >= Math.abs(e.deltaX)) {
      const factor = Math.exp(-e.deltaY * 0.0018);
      const nextZoom = clamp(camera.zoom * factor, MIN_ZOOM, MAX_ZOOM);
      const svgX = (cx - camera.pan_x) / camera.zoom;
      const svgY = (cy - camera.pan_y) / camera.zoom;
      camera.zoom = nextZoom;
      camera.pan_x = cx - svgX * nextZoom;
      camera.pan_y = cy - svgY * nextZoom;
    } else {
      camera.pan_x -= e.deltaX;
      camera.pan_y -= e.deltaY;
    }
    scheduleRender();

    if (wheelTimer !== null) clearTimeout(wheelTimer);
    wheelTimer = setTimeout(() => {
      wheelTimer = null;
      emit({
        type: "camera_commit",
        zoom: Number(camera.zoom.toFixed(4)),
        pan_x: Number(camera.pan_x.toFixed(2)),
        pan_y: Number(camera.pan_y.toFixed(2)),
      });
    }, WHEEL_COMMIT_MS);
  }

  function onContextMenu(e) {
    if (stopped) return;
    if (isInteractiveControlTarget(e.target)) return;
    if (typeof e.preventDefault === "function") e.preventDefault();
    const calloutEl = findCalloutTarget(e.target);
    const kind = calloutEl ? calloutEl.getAttribute("data-entity-kind") : null;
    const id = calloutEl ? calloutEl.getAttribute("data-entity-id") : null;
    if (kind && id) {
      selectedEntity = { kind, id };
      applySelectionHighlight();
    }
    emit({
      type: "context_menu",
      client_x: e.clientX,
      client_y: e.clientY,
      entity_kind: kind,
      entity_id: id,
    });
  }

  function onKeyDown(e) {
    if (e.code === "Space") {
      spaceHeld = true;
    } else if (e.key === "Escape" && active) {
      cancelActiveInteraction();
    }
  }

  function onKeyUp(e) {
    if (e.code === "Space") {
      spaceHeld = false;
    }
  }

  stage.addEventListener("pointerdown", onPointerDown);
  stage.addEventListener("pointermove", onPointerMove);
  stage.addEventListener("pointerup", onPointerUp);
  stage.addEventListener("pointercancel", onLostPointerCapture);
  stage.addEventListener("lostpointercapture", onLostPointerCapture);
  stage.addEventListener("wheel", onWheel, { passive: false });
  stage.addEventListener("contextmenu", onContextMenu);
  window.addEventListener("keydown", onKeyDown);
  window.addEventListener("keyup", onKeyUp);

  let resizeObserver = null;
  if (typeof ResizeObserver === "function") {
    resizeObserver = new ResizeObserver(() => {
      if (resizeTimer !== null) clearTimeout(resizeTimer);
      resizeTimer = setTimeout(() => {
        resizeTimer = null;
        emitStageSize();
      }, RESIZE_DEBOUNCE_MS);
    });
    resizeObserver.observe(stage);
  }

  function cleanup() {
    if (stopped) return;
    stopped = true;
    cancelActiveInteraction();
    if (rafId !== null && typeof window.cancelAnimationFrame === "function") {
      window.cancelAnimationFrame(rafId);
      rafId = null;
    }
    if (wheelTimer !== null) {
      clearTimeout(wheelTimer);
      wheelTimer = null;
    }
    if (resizeTimer !== null) {
      clearTimeout(resizeTimer);
      resizeTimer = null;
    }
    if (resizeObserver) {
      resizeObserver.disconnect();
      resizeObserver = null;
    }
    stage.removeEventListener("pointerdown", onPointerDown);
    stage.removeEventListener("pointermove", onPointerMove);
    stage.removeEventListener("pointerup", onPointerUp);
    stage.removeEventListener("pointercancel", onLostPointerCapture);
    stage.removeEventListener("lostpointercapture", onLostPointerCapture);
    stage.removeEventListener("wheel", onWheel);
    stage.removeEventListener("contextmenu", onContextMenu);
    window.removeEventListener("keydown", onKeyDown);
    window.removeEventListener("keyup", onKeyUp);
    delete stage.__codecardViewportCleanup;
  }

  stage.__codecardViewportCleanup = cleanup;
  applyCameraTransform();
  emitStageSize();

  while (!stopped) {
    const cmd = await dioxus.recv();
    if (!cmd || cmd.type === "destroy") {
      cleanup();
      break;
    }
    if (cmd.type === "set_camera") {
      if (wheelTimer !== null) {
        clearTimeout(wheelTimer);
        wheelTimer = null;
      }
      camera.zoom = clamp(Number(cmd.zoom) || 1.0, MIN_ZOOM, MAX_ZOOM);
      camera.pan_x = Number(cmd.pan_x) || 0.0;
      camera.pan_y = Number(cmd.pan_y) || 0.0;
      applyCameraTransform();
    } else if (cmd.type === "select_callout") {
      selectedEntity = { kind: cmd.entity_kind || null, id: cmd.entity_id || null };
      applySelectionHighlight();
    } else if (cmd.type === "clear_selection") {
      selectedEntity = { kind: null, id: null };
      applySelectionHighlight();
    }
  }
}
