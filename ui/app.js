// hudson-fleet 화면: 워크플로우(DAG)와 Job 을 보여 주고, 실행하고, 승인하고, 진행 출력을 본다.
// 서버에서 온 값은 모두 글자로만 넣는다 (textContent). innerHTML 은 쓰지 않는다.
//
// 주소 뒤 # 로 보는 곳을 정한다: #flows · #flow-<실행 번호> · #jobs · #run-<실행 번호>
{
  const $ = (id) => document.getElementById(id)

  // h('div', { class: 'x', onclick: fn }, '글자', 다른요소) — HTML 요소 만들기
  function h(tag, props = {}, ...kids) {
    const el = document.createElement(tag)
    for (const [k, v] of Object.entries(props)) {
      if (v == null || v === false) continue
      if (k === 'class') el.className = v
      else if (k.startsWith('on')) el.addEventListener(k.slice(2), v)
      else el.setAttribute(k, v === true ? '' : v)
    }
    for (const kid of kids.flat()) if (kid != null && kid !== false) el.append(kid)
    return el
  }
  // SVG 요소 만들기
  const NS = 'http://www.w3.org/2000/svg'
  function s(tag, attrs = {}, ...kids) {
    const el = document.createElementNS(NS, tag)
    for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v)
    el.append(...kids)
    return el
  }

  const STATUS = { running: '도는 중', success: '성공', failed: '실패', stopped: '멈춤', pending: '대기', waiting: '나를 기다림', skipped: '건너뜀' }
  const pill = (st) => h('span', { class: `pill ${st}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), STATUS[st] || st)

  const pad = (n) => String(n).padStart(2, '0')
  function when(sec) {
    if (!sec) return '-'
    const d = new Date(sec * 1000)
    const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`
    return d.toDateString() === new Date().toDateString() ? `오늘 ${hm}` : `${d.getMonth() + 1}월 ${d.getDate()}일 ${hm}`
  }
  function took(from, to) {
    if (!from) return ''
    const s = Math.max(0, (to || Math.floor(Date.now() / 1000)) - from)
    return s < 60 ? `${s}초` : s < 3600 ? `${Math.floor(s / 60)}분 ${s % 60}초` : `${Math.floor(s / 3600)}시간 ${Math.floor((s % 3600) / 60)}분`
  }
  const shq = (t) => (/^[\w@%+=:,./~-]+$/.test(t) ? t : `'${t.replace(/'/g, `'\\''`)}'`)
  const cut = (t, n) => (t && t.length > n ? `${t.slice(0, n)}…` : t)

  async function api(path, body) {
    const opts = body ? { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) } : { cache: 'no-store' }
    const r = await fetch(path, opts)
    const data = await r.json().catch(() => ({}))
    if (!r.ok) throw new Error(data.error || `요청 실패 (${r.status})`)
    return data
  }

  function toast(msg) {
    const t = $('toast')
    t.textContent = msg
    t.hidden = false
    clearTimeout(toast.timer)
    toast.timer = setTimeout(() => (t.hidden = true), 5000)
  }

  async function copy(text, btn) {
    try {
      await navigator.clipboard.writeText(text)
      btn.textContent = '복사됨'
    } catch {
      btn.textContent = '직접 복사해 주세요'
    }
    setTimeout(() => (btn.textContent = '복사'), 1500)
  }

  const item = (k, v) => h('div', {}, h('dt', {}, k), h('dd', {}, v))
  const block = (title, ...kids) => h('div', { class: 'block' }, h('h3', {}, title), ...kids)

  // ── 보는 곳 ──

  const sel = { view: 'flows', flowRun: null, step: null, run: null }
  let shownFlow = null // 지금 보이는 워크플로우 실행 (도는 중이면 계속 새로 읽는다)
  let shownStep = null // 지금 보이는 단계의 Job 실행
  let shownRun = null // Job 화면에서 보이는 실행

  function route() {
    const hash = location.hash
    let m
    if ((m = hash.match(/^#flow-(\d+)$/))) Object.assign(sel, { view: 'flows', flowRun: Number(m[1]) })
    else if ((m = hash.match(/^#run-(\d+)$/))) Object.assign(sel, { view: 'jobs', run: Number(m[1]) })
    else if (hash === '#jobs') Object.assign(sel, { view: 'jobs', run: null })
    else Object.assign(sel, { view: 'flows', flowRun: null })
    if (sel.view === 'flows' && sel.flowRun !== shownFlow?.id) { shownFlow = null; sel.step = null; shownStep = null }
    if (sel.view === 'jobs' && sel.run !== shownRun?.id) shownRun = null
    $('view-flows').hidden = sel.view !== 'flows'
    $('view-jobs').hidden = sel.view !== 'jobs'
    for (const a of document.querySelectorAll('.menu .item[data-view]')) {
      const on = a.dataset.view === sel.view
      a.classList.toggle('on', on)
      if (on) a.setAttribute('aria-current', 'page')
      else a.removeAttribute('aria-current')
    }
    if (!sel.flowRun) { $('flow-detail').hidden = true; $('step-detail').hidden = true }
    if (!sel.run) $('detail').hidden = true
    tick()
  }
  window.addEventListener('hashchange', route)
  const go = (hash) => (location.hash === hash ? route() : (location.hash = hash))

  // ── 서버 상태와 나를 기다리는 일 ──

  async function refreshStatus() {
    try {
      const st = await api('/api/status')
      $('state').textContent = '이 Mac 서버 켜짐'
      $('dot').classList.add('on')
      $('version').textContent = `v${st.version}`
      for (const el of document.querySelectorAll('.dir')) el.textContent = `${st.jobs_dir}/${el.dataset.sub}`
    } catch {
      $('state').textContent = '서버 꺼짐'
      $('dot').classList.remove('on')
    }
  }

  async function refreshWaiting() {
    let data
    try { data = await api('/api/waiting') } catch { return }
    const list = data.waiting
    const badge = $('waiting-count')
    badge.hidden = list.length === 0
    badge.textContent = String(list.length)
    $('waiting').replaceChildren(...(list.length
      ? list.map((w) => h('a', { class: 'wait', href: `#flow-${w.flow_run_id}` },
          h('span', { class: 'wdot', 'aria-hidden': 'true' }),
          h('span', {}, h('b', {}, w.flow_name), h('span', { class: 'wsub' }, cut(w.message || '승인', 40)))))
      : [h('p', { class: 'wnone' }, '없어요')]))
  }

  // ── 워크플로우 ──

  const FLOW_EXAMPLE = [
    'name = "README 요약하고 승인"',
    '',
    '[[steps]]',
    'job = "hello"            # jobs/hello.toml',
    '',
    '[[steps]]',
    'approve = "요약이 괜찮나요?"',
    'needs = ["hello"]',
  ].join('\n')

  async function refreshFlows() {
    let data
    try { data = await api('/api/flows') } catch { return }
    const rows = data.flows.map(({ flow, last_run: last }) =>
      h('div', { class: 'row' },
        h('div', { class: 'grow' },
          h('div', { class: 'title' }, flow.name),
          h('div', { class: 'sub' }, h('code', {}, flow.id), `  단계 ${flow.steps.length}개`)),
        last
          ? h('button', { class: 'last', type: 'button', onclick: () => go(`#flow-${last.id}`), 'aria-label': `${flow.name} 마지막 실행 보기` },
              pill(last.waiting ? 'waiting' : last.status), h('span', { class: 'sub' }, when(last.started_at)))
          : h('span', { class: 'sub' }, '아직 안 돌림'),
        h('button', { class: 'btn', type: 'button', disabled: last?.status === 'running', onclick: () => runFlow(flow.id) }, '실행')))
    const problems = data.problems.map((p) => h('div', { class: 'problem' }, h('b', {}, p.file), h('span', {}, p.message)))
    const empty = h('div', { class: 'empty' },
      h('p', {}, h('code', {}, `${data.jobs_dir}/flows/이름.toml`), ' 파일을 만들면 여기에 나타나요. needs 로 앞 단계를 적고, approve 로 승인 칸을 넣어요.'),
      h('pre', {}, FLOW_EXAMPLE))
    $('flows').replaceChildren(...(rows.length ? rows : [empty]), ...problems)
  }

  async function refreshFlowRuns() {
    let data
    try { data = await api('/api/flow-runs') } catch { return }
    const rows = data.runs.map((r) =>
      h('button', { class: `row run${r.id === sel.flowRun ? ' sel' : ''}`, type: 'button', onclick: () => go(`#flow-${r.id}`) },
        pill(r.waiting ? 'waiting' : r.status),
        h('span', { class: 'grow title' }, r.flow_name),
        h('span', { class: 'sub nowrap' }, `${when(r.started_at)}, ${took(r.started_at, r.ended_at)}`)))
    $('flow-runs').replaceChildren(...(rows.length ? rows : [h('p', { class: 'sub' }, '아직 실행한 적이 없어요.')]))
  }

  async function runFlow(id) {
    try {
      const { id: runId } = await api('/api/flow-run', { flow: id })
      go(`#flow-${runId}`)
    } catch (e) {
      toast(e.message)
    }
  }

  // 단계 상태 그림 (그래프 칸과 목록에 같이 쓴다)
  function icon(st, size = 22) {
    const g = s('svg', { width: size, height: size, viewBox: '0 0 20 20', 'aria-hidden': 'true', class: 'nicon' })
    const fill = (color) => s('circle', { cx: 10, cy: 10, r: 9, fill: color })
    const line = (d, color, w = 2) => s('path', { d, stroke: color, 'stroke-width': w, fill: 'none', 'stroke-linecap': 'round', 'stroke-linejoin': 'round' })
    if (st === 'success') g.append(fill('#111214'), line('M6.5 10.2 L8.8 12.5 L13.5 7.6', '#fff'))
    else if (st === 'failed') g.append(fill('#b3261e'), line('M7 7 L13 13 M13 7 L7 13', '#fff'))
    else if (st === 'running') { g.append(s('circle', { cx: 10, cy: 10, r: 8, fill: 'none', stroke: '#c9d6ff', 'stroke-width': 2.4 }), line('M10 2 A8 8 0 0 1 18 10', '#1f5eff', 2.4)); g.classList.add('spin') }
    else if (st === 'waiting') g.append(fill('#111214'), s('circle', { cx: 10, cy: 7.8, r: 2.4, fill: 'none', stroke: '#ff4f00', 'stroke-width': 1.8 }), line('M5.8 15 C6.3 12.6 8 11.4 10 11.4 C12 11.4 13.7 12.6 14.2 15', '#ff4f00', 1.8))
    else if (st === 'stopped') g.append(fill('#8d9299'), s('rect', { x: 7, y: 7, width: 6, height: 6, rx: 1, fill: '#fff' }))
    else g.append(s('circle', { cx: 10, cy: 10, r: 8.5, fill: 'none', stroke: '#8d9299', 'stroke-width': 1.6, 'stroke-dasharray': '3 3' }))
    return g
  }

  function nodeSub(st) {
    if (st.kind === 'approve') return { waiting: '나를 기다림', success: '승인함', failed: '거절함', pending: '앞 단계를 기다림', skipped: '건너뜀', stopped: '멈춤' }[st.status] || st.status
    const t = st.run ? took(st.run.started_at, st.run.ended_at) : ''
    return st.status === 'pending' ? '앞 단계를 기다림' : `${STATUS[st.status] || st.status}${t ? ` ${t}` : ''}`
  }

  // DAG 그리기: 앞 단계가 없는 단계를 왼쪽에, needs 를 따라 오른쪽으로. 같은 줄의 단계는 동시에 돈다.
  function graph(steps) {
    const byId = new Map(steps.map((st) => [st.step_id, st]))
    const level = new Map()
    const lv = (id, depth = 0) => {
      if (level.has(id)) return level.get(id)
      const st = byId.get(id)
      const v = st && st.needs.length && depth <= steps.length ? 1 + Math.max(...st.needs.map((n) => lv(n, depth + 1))) : 0
      level.set(id, v)
      return v
    }
    steps.forEach((st) => lv(st.step_id))
    const cols = []
    for (const st of steps) (cols[level.get(st.step_id)] ||= []).push(st)
    const W = 200, H = 84, GX = 64, GY = 20, P = 20
    const rows = Math.max(...cols.map((c) => c.length))
    const width = P * 2 + cols.length * W + (cols.length - 1) * GX
    const height = P * 2 + rows * H + (rows - 1) * GY
    const pos = new Map()
    cols.forEach((c, ci) => {
      const top = P + ((rows - c.length) * (H + GY)) / 2
      c.forEach((st, ri) => pos.set(st.step_id, { x: P + ci * (W + GX), y: top + ri * (H + GY) }))
    })
    const marker = (id, color) => s('marker', { id, viewBox: '0 0 10 10', refX: 8, refY: 5, markerWidth: 6, markerHeight: 6, orient: 'auto-start-reverse' }, s('path', { d: 'M0 0 L10 5 L0 10 Z', fill: color }))
    const edges = s('svg', { class: 'edges', width, height, viewBox: `0 0 ${width} ${height}`, 'aria-hidden': 'true' },
      s('defs', {}, marker('ah-done', '#5f636a'), marker('ah-todo', '#a3a8af')))
    for (const st of steps) {
      for (const n of st.needs) {
        const a = pos.get(n), b = pos.get(st.step_id)
        if (!a || !b) continue
        const x1 = a.x + W, y1 = a.y + H / 2, x2 = b.x - 3, y2 = b.y + H / 2, mx = (x1 + x2) / 2
        const ok = byId.get(n)?.status === 'success'
        edges.append(s('path', { d: `M${x1} ${y1} C${mx} ${y1} ${mx} ${y2} ${x2} ${y2}`, class: ok ? 'edge done' : 'edge', 'marker-end': `url(#${ok ? 'ah-done' : 'ah-todo'})` }))
      }
    }
    const nodes = steps.map((st) => {
      const p = pos.get(st.step_id)
      return h('button', {
        type: 'button',
        class: `node ${st.status}${sel.step === st.step_id ? ' sel' : ''}`,
        style: `left:${p.x}px;top:${p.y}px;width:${W}px;height:${H}px`,
        'aria-label': `${st.title}, ${nodeSub(st)}`,
        onclick: () => pickStep(st.step_id),
      }, icon(st.status), h('span', { class: 'ntext' }, h('b', {}, st.title), h('span', {}, nodeSub(st))))
    })
    return h('div', { class: 'graph-wrap' }, h('div', { class: 'graph', style: `width:${width}px;height:${height}px` }, edges, ...nodes))
  }

  function progress(steps) {
    const done = steps.filter((st) => st.status === 'success').length
    return h('div', { class: 'progress' },
      h('div', { class: 'bar', role: 'img', 'aria-label': `${steps.length}단계 중 ${done}단계 끝` }, steps.map((st) => h('span', { class: `seg ${st.status}` }))),
      h('span', { class: 'sub' }, `${steps.length}단계 중 ${done}단계 끝`))
  }

  // 승인 칸: 앞 단계들의 결과를 보여 주고 승인·거절을 받는다
  function approvalCard(st, steps) {
    const noteId = `note-${st.step_id}`
    const note = h('textarea', { id: noteId, rows: 2, 'data-step': st.step_id, placeholder: '거절하면 이 메모가 이유로 남아요' })
    const before = st.needs.map((n) => steps.find((x) => x.step_id === n)).filter(Boolean)
    return h('div', { class: 'approve' },
      h('div', { class: 'approve-head' }, pill('waiting'), h('span', { class: 'sub' }, `${when(st.started_at)}부터`)),
      h('h3', {}, st.message || '다음으로 넘어갈까요?'),
      before.length ? h('ul', { class: 'before' }, before.map((b) =>
        h('li', {}, icon(b.status, 18), h('span', {}, h('b', {}, b.title), h('span', { class: 'sub' }, cut(b.run?.result || b.note || nodeSub(b), 220)))))) : null,
      h('label', { for: noteId, class: 'sub' }, '메모'),
      note,
      h('div', { class: 'actions' },
        h('button', { class: 'btn', type: 'button', onclick: () => decide(st.step_id, true, note.value) }, '승인'),
        h('button', { class: 'btn ghost', type: 'button', onclick: () => decide(st.step_id, false, note.value) }, '거절')))
  }

  async function decide(step, ok, note) {
    try {
      await api(`/api/flow-runs/${sel.flowRun}/decide`, { step, ok, note })
      shownFlow = null
      tick()
    } catch (e) {
      toast(e.message)
    }
  }

  async function stopFlow(id) {
    try { await api(`/api/flow-runs/${id}/stop`, {}) } catch (e) { toast(e.message) }
    tick()
  }

  async function refreshFlowDetail() {
    if (!sel.flowRun) return
    let data
    try { data = await api(`/api/flow-runs/${sel.flowRun}`) } catch (e) { toast(e.message); return }
    const fr = data.flow_run
    const steps = data.steps
    shownFlow = fr
    const waiting = steps.filter((st) => st.status === 'waiting')
    const box = $('flow-detail')
    // 다시 그려도 쓰던 메모가 지워지지 않게
    const kept = {}
    for (const t of box.querySelectorAll('textarea[data-step]')) kept[t.dataset.step] = { v: t.value, f: document.activeElement === t }
    box.hidden = false
    box.replaceChildren(
      h('div', { class: 'dhead' },
        h('h2', {}, fr.flow_name),
        pill(waiting.length ? 'waiting' : fr.status),
        fr.status === 'running' ? h('button', { class: 'btn ghost', type: 'button', onclick: () => stopFlow(fr.id) }, '멈추기') : null),
      h('dl', { class: 'meta' }, item('실행', `#${fr.id}`), item('시작', when(fr.started_at)), item('걸린 시간', took(fr.started_at, fr.ended_at))),
      progress(steps),
      fr.error ? h('p', { class: 'error' }, fr.error) : null,
      graph(steps),
      ...waiting.map((st) => approvalCard(st, steps)),
      h('p', { class: 'sub' }, '단계를 누르면 그 Job 의 진행 기록이 아래에 보여요.'))
    for (const t of box.querySelectorAll('textarea[data-step]')) {
      const k = kept[t.dataset.step]
      if (k) { t.value = k.v; if (k.f) t.focus() }
    }
    if (sel.step) {
      const st = steps.find((x) => x.step_id === sel.step)
      if (st?.run_id && (!shownStep || shownStep.id !== st.run_id || shownStep.status === 'running')) refreshStepDetail(st)
    }
  }

  function pickStep(stepId) {
    sel.step = stepId
    shownStep = null
    refreshFlowDetail()
    const box = $('step-detail')
    box.hidden = false
    box.replaceChildren(h('p', { class: 'sub' }, 'Job 을 아직 시작하지 않았거나 Job 이 아닌 단계예요.'))
  }

  async function refreshStepDetail(st) {
    let data
    try { data = await api(`/api/runs/${st.run_id}`) } catch { return }
    shownStep = data.run
    const box = $('step-detail')
    box.hidden = false
    box.replaceChildren(...runView(data, { title: `${st.title} 단계`, jobLink: true }))
    scrollEvents(box, data.run)
  }

  // ── Job ──

  const JOB_EXAMPLE = [
    'name = "README 한 줄 요약"',
    'folder = "~/dev/내-프로젝트"',
    'prompt = "README.md 를 읽고 한 문장으로 요약해 줘. 파일은 고치지 마."',
    'check = "test -f README.md"',
    'tools = ["Read"]',
    'model = "haiku"',
    'timeout = "5m"',
  ].join('\n')

  async function refreshJobs() {
    let data
    try { data = await api('/api/jobs') } catch { return }
    const rows = data.jobs.map(({ job, last_run: last }) =>
      h('div', { class: 'row' },
        h('div', { class: 'grow' },
          h('div', { class: 'title' }, job.name),
          h('div', { class: 'sub' }, h('code', {}, job.id), `  ${job.folder}`)),
        last
          ? h('button', { class: 'last', type: 'button', onclick: () => go(`#run-${last.id}`), 'aria-label': `${job.name} 마지막 실행 보기` }, pill(last.status), h('span', { class: 'sub' }, when(last.started_at)))
          : h('span', { class: 'sub' }, '아직 안 돌림'),
        h('button', { class: 'btn', type: 'button', disabled: last?.status === 'running', onclick: () => runJob(job.id) }, '실행')))
    const problems = data.problems.map((p) => h('div', { class: 'problem' }, h('b', {}, p.file), h('span', {}, p.message)))
    const empty = h('div', { class: 'empty' },
      h('p', {}, h('code', {}, `${data.jobs_dir}/jobs/이름.toml`), ' 파일을 만들면 여기에 나타나요.'),
      h('pre', {}, JOB_EXAMPLE))
    $('jobs').replaceChildren(...(rows.length ? rows : [empty]), ...problems)
  }

  async function refreshRuns() {
    let data
    try { data = await api('/api/runs') } catch { return }
    const rows = data.runs.map((r) =>
      h('button', { class: `row run${r.id === sel.run ? ' sel' : ''}`, type: 'button', onclick: () => go(`#run-${r.id}`) },
        pill(r.status),
        h('span', { class: 'grow title' }, r.job_name),
        h('span', { class: 'sub nowrap' }, `${when(r.started_at)}, ${took(r.started_at, r.ended_at)}`)))
    $('runs').replaceChildren(...(rows.length ? rows : [h('p', { class: 'sub' }, '아직 실행한 적이 없어요.')]))
  }

  async function runJob(jobId) {
    try {
      const { id } = await api('/api/run', { job: jobId })
      go(`#run-${id}`)
    } catch (e) {
      toast(e.message)
    }
  }

  async function stopRun(id) {
    try { await api(`/api/runs/${id}/stop`, {}) } catch (e) { toast(e.message) }
    tick()
  }

  const KIND = { start: '시작', text: '에이전트', tool: '도구', tool_result: '결과', result: '마지막 답', fleet: '실행기', stderr: '오류 출력' }

  // Job 실행 하나의 내용 (Job 화면과 워크플로우의 단계 아래에 같이 쓴다)
  function runView(data, { title, jobLink } = {}) {
    const r = data.run
    const resume = r.session_id ? `cd ${shq(r.folder)} && claude --resume ${r.session_id}` : null
    const events = h('ol', { class: 'events' }, data.events.map((e) =>
      h('li', { class: `ev ${e.kind}${e.ok === false ? ' bad' : ''}` }, h('span', { class: 'kind' }, KIND[e.kind] || e.kind), h('span', { class: 'etext' }, e.text))))
    return [
      h('div', { class: 'dhead' },
        h('h2', {}, title || r.job_name),
        pill(r.status),
        r.status === 'running' ? h('button', { class: 'btn ghost', type: 'button', onclick: () => stopRun(r.id) }, '멈추기') : null,
        jobLink ? h('a', { class: 'more', href: `#run-${r.id}` }, 'Job 화면에서 보기') : null),
      h('dl', { class: 'meta' },
        item('실행', `#${r.id}`),
        item('시작', when(r.started_at)),
        item('걸린 시간', took(r.started_at, r.ended_at)),
        item('시도', `${r.attempt}번째`),
        r.cost_usd != null ? item('비용', `$${r.cost_usd.toFixed(4)}`) : null),
      r.error ? h('p', { class: 'error' }, r.error) : null,
      r.result ? block('에이전트의 마지막 답', h('p', { class: 'result' }, r.result)) : null,
      r.check_ok != null ? block(r.check_ok ? '확인 명령 통과' : '확인 명령 실패', r.check_output ? h('pre', {}, r.check_output) : null) : null,
      resume ? block('이어서 대화하기', h('div', { class: 'copy' }, h('code', {}, resume), h('button', { class: 'btn ghost', type: 'button', onclick: (ev) => copy(resume, ev.currentTarget) }, '복사'))) : null,
      block('진행 기록', events),
    ]
  }

  function scrollEvents(box, run) {
    if (run.status !== 'running') return
    const ev = box.querySelector('.events')
    if (ev) ev.scrollTop = ev.scrollHeight
  }

  async function refreshDetail() {
    if (!sel.run) return
    let data
    try { data = await api(`/api/runs/${sel.run}`) } catch (e) { toast(e.message); return }
    shownRun = data.run
    const box = $('detail')
    box.hidden = false
    box.replaceChildren(...runView(data))
    scrollEvents(box, data.run)
  }

  // ── 2초마다 새로 읽기 ──

  let busy = false
  async function tick() {
    if (busy) return
    busy = true
    try {
      const jobs = [refreshStatus(), refreshWaiting()]
      if (sel.view === 'flows') {
        jobs.push(refreshFlows(), refreshFlowRuns())
        if (sel.flowRun && (!shownFlow || shownFlow.status === 'running')) jobs.push(refreshFlowDetail())
      } else {
        jobs.push(refreshJobs(), refreshRuns())
        if (sel.run && (!shownRun || shownRun.status === 'running')) jobs.push(refreshDetail())
      }
      await Promise.all(jobs)
    } finally {
      busy = false
    }
  }

  route()
  setInterval(tick, 2000)
}
