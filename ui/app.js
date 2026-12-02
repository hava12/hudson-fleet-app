// Job 화면: 저장한 Job 을 보여 주고, 실행하고, 실행 기록과 진행 출력을 본다.
// 서버에서 온 값은 모두 글자로만 넣는다 (textContent). innerHTML 은 쓰지 않는다.
{
  const $ = (id) => document.getElementById(id)

  // h('div', { class: 'x', onclick: fn }, '글자', 다른요소) — 요소 만들기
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

  const STATUS = { running: '도는 중', success: '성공', failed: '실패', stopped: '멈춤' }
  const pill = (s) => h('span', { class: `pill ${s}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), STATUS[s] || s)

  const pad = (n) => String(n).padStart(2, '0')
  function when(sec) {
    const d = new Date(sec * 1000)
    const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`
    return d.toDateString() === new Date().toDateString() ? `오늘 ${hm}` : `${d.getMonth() + 1}월 ${d.getDate()}일 ${hm}`
  }
  function took(run) {
    const end = run.ended_at || Math.floor(Date.now() / 1000)
    const s = Math.max(0, end - run.started_at)
    return s < 60 ? `${s}초` : `${Math.floor(s / 60)}분 ${s % 60}초`
  }
  const shq = (s) => (/^[\w@%+=:,./~-]+$/.test(s) ? s : `'${s.replace(/'/g, `'\\''`)}'`)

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

  let selected = Number((location.hash.match(/^#run-(\d+)$/) || [])[1]) || null
  let shown = null // 지금 보이는 실행 (도는 중이면 계속 새로 읽는다)

  async function refreshStatus() {
    try {
      const s = await api('/api/status')
      $('state').textContent = '켜짐'
      $('dot').classList.add('on')
      $('version').textContent = `v${s.version}`
      $('jobs-dir').textContent = s.jobs_dir
    } catch {
      $('state').textContent = '꺼짐'
      $('dot').classList.remove('on')
    }
  }

  const EXAMPLE = [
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
          ? h('button', { class: 'last', type: 'button', onclick: () => select(last.id), 'aria-label': `${job.name} 마지막 실행 보기` }, pill(last.status), h('span', { class: 'sub' }, when(last.started_at)))
          : h('span', { class: 'sub' }, '아직 안 돌림'),
        h('button', { class: 'btn', type: 'button', disabled: last?.status === 'running', onclick: () => run(job.id) }, '실행')))
    const problems = data.problems.map((p) => h('div', { class: 'problem' }, h('b', {}, p.file), h('span', {}, p.message)))
    const empty = h('div', { class: 'empty' },
      h('p', {}, h('code', {}, `${data.jobs_dir}/jobs/이름.toml`), ' 파일을 만들면 여기에 나타나요.'),
      h('pre', {}, EXAMPLE))
    $('jobs').replaceChildren(...(rows.length ? rows : [empty]), ...problems)
  }

  async function refreshRuns() {
    let data
    try { data = await api('/api/runs') } catch { return }
    const rows = data.runs.map((r) =>
      h('button', { class: `row run${r.id === selected ? ' sel' : ''}`, type: 'button', onclick: () => select(r.id) },
        pill(r.status),
        h('span', { class: 'grow title' }, r.job_name),
        h('span', { class: 'sub nowrap' }, `${when(r.started_at)}, ${took(r)}`)))
    $('runs').replaceChildren(...(rows.length ? rows : [h('p', { class: 'sub' }, '아직 실행한 적이 없어요.')]))
  }

  async function run(jobId) {
    try {
      const { id } = await api('/api/run', { job: jobId })
      select(id)
      refreshJobs()
    } catch (e) {
      toast(e.message)
    }
  }

  async function stop(id) {
    try { await api(`/api/runs/${id}/stop`, {}) } catch (e) { toast(e.message) }
    refreshDetail()
  }

  function select(id) {
    selected = id
    shown = null
    history.replaceState(null, '', `#run-${id}`)
    refreshDetail()
    refreshRuns()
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

  const KIND = { start: '시작', text: '에이전트', tool: '도구', tool_result: '결과', result: '마지막 답', fleet: '실행기', stderr: '오류 출력' }
  const item = (k, v) => h('div', {}, h('dt', {}, k), h('dd', {}, v))
  const block = (title, ...kids) => h('div', { class: 'block' }, h('h3', {}, title), ...kids)

  async function refreshDetail() {
    if (!selected) return
    let data
    try { data = await api(`/api/runs/${selected}`) } catch (e) { toast(e.message); return }
    const r = data.run
    shown = r
    const resume = r.session_id ? `cd ${shq(r.folder)} && claude --resume ${r.session_id}` : null
    const events = h('ol', { class: 'events' }, data.events.map((e) =>
      h('li', { class: `ev ${e.kind}${e.ok === false ? ' bad' : ''}` }, h('span', { class: 'kind' }, KIND[e.kind] || e.kind), h('span', { class: 'etext' }, e.text))))
    const box = $('detail')
    box.hidden = false
    box.replaceChildren(
      h('div', { class: 'dhead' },
        h('h2', {}, r.job_name),
        pill(r.status),
        r.status === 'running' ? h('button', { class: 'btn ghost', type: 'button', onclick: () => stop(r.id) }, '멈추기') : null),
      h('dl', { class: 'meta' },
        item('실행', `#${r.id}`),
        item('시작', when(r.started_at)),
        item('걸린 시간', took(r)),
        item('시도', `${r.attempt}번째`),
        r.cost_usd != null ? item('비용', `$${r.cost_usd.toFixed(4)}`) : null),
      r.error ? h('p', { class: 'error' }, r.error) : null,
      r.result ? block('에이전트의 마지막 답', h('p', { class: 'result' }, r.result)) : null,
      r.check_ok != null ? block(r.check_ok ? '확인 명령 통과' : '확인 명령 실패', r.check_output ? h('pre', {}, r.check_output) : null) : null,
      resume ? block('이어서 대화하기', h('div', { class: 'copy' }, h('code', {}, resume), h('button', { class: 'btn ghost', type: 'button', onclick: (ev) => copy(resume, ev.currentTarget) }, '복사'))) : null,
      block('진행 기록', events))
    if (r.status === 'running') events.scrollTop = events.scrollHeight
  }

  async function tick() {
    await Promise.all([refreshStatus(), refreshJobs(), refreshRuns()])
    if (selected && (!shown || shown.status === 'running')) refreshDetail()
  }

  tick()
  setInterval(tick, 2000)
}
