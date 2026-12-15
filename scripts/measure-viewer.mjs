// Only the viewer's animation callback is timed. Drain queries outside the
// measured frames, and reject disjoint GPU clocks instead of reporting zeros.
export function installFrameTimer() {
  let capture;
  const schedule = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = (fn) => schedule((stamp) => {
    if (!capture || fn.name !== "animate") return fn(stamp);
    const { gl, ext, queries } = capture;
    const query = gl.createQuery();
    gl.beginQuery(ext.TIME_ELAPSED_EXT, query);
    try {
      return fn(stamp);
    } finally {
      gl.endQuery(ext.TIME_ELAPSED_EXT);
      queries.push(query);
    }
  });
  window.measureCity = async () => {
    const gl = document.querySelector("#app canvas").getContext("webgl2");
    const ext = gl.getExtension("EXT_disjoint_timer_query_webgl2");
    const queries = [];
    const stamps = [];
    if (ext) {
      gl.getParameter(ext.GPU_DISJOINT_EXT);
      capture = { gl, ext, queries };
    }
    for (let n = 0; n <= 60; n++) stamps.push(await new Promise(schedule));
    capture = null;
    const dt = stamps.slice(1).map((t,i) => t - stamps[i]).sort((a,b) => a-b);
    const report = { frame_p50_ms: dt[29], frame_p95_ms: dt[56], gpu: null };
    if (!ext) return report;
    try {
      if (!queries.length) throw new Error("No viewer frames sampled");
      const ready = () => gl.getQueryParameter(queries.at(-1), gl.QUERY_RESULT_AVAILABLE);
      for (let i = 0; i < 60 && !ready(); i++) await new Promise(schedule);
      if (ready() && !gl.getParameter(ext.GPU_DISJOINT_EXT)) {
        const ms = queries.map((q) => gl.getQueryParameter(q, gl.QUERY_RESULT) / 1e6).sort((a,b) => a-b);
        const percentile = (q) => ms[Math.ceil(ms.length * q) - 1];
        if (ms[0] > 0) report.gpu = { frames: ms.length, p50_ms: percentile(0.5), p95_ms: percentile(0.95) };
      }
    } finally {
      for (const query of queries) gl.deleteQuery(query);
    }
    return report;
  };
}
