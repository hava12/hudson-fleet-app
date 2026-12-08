// 작업대 (IDE 같은 틀): 왼쪽 아이콘 줄 · 탐색 나무 · 가운데 탭 · 옆 묶음 · 아래 패널 · 상태 줄 · 명령 팔레트 · 테마.
// 화면(현황·Tasks·Sessions·Workflows·Projects·설정)은 그대로 두고, 주소(#…)를 탭으로 연다.
// 탭을 누르면 그 주소로 가고(app.js route 가 화면을 그림), 닫으면 옆 탭으로 간다. 열어 둔 탭은 이 브라우저에 기억한다.
// 옆 묶음은 바뀐 내용처럼 혼자 그릴 수 있는 것을 오른쪽에 나란히 연다 (HFWB.side.open).
window.HFWB = (() => {
  const $ = (id) => document.getElementById(id)
  const HF = window.HF
  const { h } = HF
  const store = {
    get(k, d) { try { const v = localStorage.getItem(k); return v == null ? d : v } catch { return d } },
    set(k, v) { try { localStorage.setItem(k, v) } catch { /* 기억 못 해도 됨 */ } },
  }
  const solo = document.body.classList.contains('solo')
  const cut = (s, n) => { s = String(s || ''); return s.length > n ? `${s.slice(0, n - 1)}…` : s }
  const AG = { claude: '#d97757', codex: '#10a37f', agy: '#4285f4', shell: '#8a8f97' }

  // ── 테마: 시스템 · 밝게 · 어둡게 ──
  // 처음엔 밝게 (다크는 고를 때만, 시스템은 macOS 설정을 따름)
  const THEMES = [['light', '밝게'], ['dark', '어둡게'], ['', '시스템']]
  function applyTheme(t) {
    if (t) document.documentElement.dataset.theme = t
    else delete document.documentElement.dataset.theme
    store.set('hftheme', t)
    const b = $('wbs-theme')
    if (b) b.textContent = `테마 ${THEMES.find((x) => x[0] === t)?.[1] || '시스템'}`
  }
  const nextTheme = () => { const i = THEMES.findIndex((x) => x[0] === store.get('hftheme', 'light')); applyTheme(THEMES[(i + 1) % THEMES.length][0]) }
  applyTheme(store.get('hftheme', 'light'))
  if (solo) return { side: { open: () => false, close() {}, has: () => false } }

  // ── 데이터: 세션은 3초마다, 나머지는 15초마다 ──
  const data = { sessions: [], projects: [], flows: [], jobs: [], runs: [], usage: null }
  const get = async (path) => { try { return await HF.api(path) } catch { return null } }
  async function loadFast() {
    const [s, r] = await Promise.all([get('/api/sessions'), get('/api/runs?limit=12')])
    if (Array.isArray(s)) data.sessions = s
    if (r?.runs) data.runs = r.runs
    drawAll()
  }
  async function loadSlow() {
    const [p, f, j, u] = await Promise.all([get('/api/projects'), get('/api/flows'), get('/api/jobs'), get('/api/usage')])
    if (Array.isArray(p)) data.projects = p
    if (f?.flows) data.flows = f.flows
    if (j?.jobs) data.jobs = j.jobs
    if (u) data.usage = u
    drawAll()
  }

  // ── 탭: 주소 → 탭 열쇠 ──
  function keyOf(hash) {
    let m
    if (!hash || hash === '#' || hash === '#live' || /^#assign-/.test(hash)) return 'live'
    if ((m = hash.match(/^#sessions?-([0-9a-f-]{36})$/))) return `session:${m[1]}`
    if (/^#sessions?$/.test(hash)) return 'sessions'
    if (/^#tasks?(-\d+)?$/.test(hash)) return 'tasks'
    if ((m = hash.match(/^#para-(\d+)$/))) return `para:${m[1]}`
    if (hash === '#para') return 'para'
    if ((m = hash.match(/^#run-(\d+)$/))) return `run:${m[1]}`
    if ((m = hash.match(/^#job-(.+)$/))) return `job:${m[1]}`
    if (hash === '#jobs') return 'jobs'
    if ((m = hash.match(/^#wf-(.+)$/))) return `wf:${m[1]}`
    if ((m = hash.match(/^#flowedit(?:-(.+))?$/))) return `flowedit:${m[1] || ''}`
    if ((m = hash.match(/^#flow-(\d+)$/))) return `flowrun:${m[1]}`
    if (hash === '#flows') return 'flows'
    if (hash === '#settings') return 'settings'
    return hash.slice(1)
  }
  function tabInfo(t) {
    const [kind, id] = t.key.split(/:(.*)/s)
    const dec = (x) => { try { return decodeURIComponent(x) } catch { return x } }
    switch (kind) {
      case 'live': return { title: '현황' }
      case 'tasks': return { title: t.hash.match(/-(\d+)$/) ? `작업 #${t.hash.match(/-(\d+)$/)[1]}` : 'Tasks' }
      case 'sessions': return { title: 'Sessions' }
      case 'session': {
        const x = data.sessions.find((s) => s.sid === id)
        const name = x ? (x.title || x.name || id.slice(0, 8)) : id.slice(0, 8)
        return { title: cut(name, 28), dot: AG[x?.agent || 'claude'], sub: x?.helper_of?.auto ? `${x.helper_of.level}단계` : '', live: x?.live, group: x?.group }
      }
      case 'para': return { title: id ? (data.projects.find((p) => String(p.id) === id)?.name || `프로젝트 #${id}`) : 'Projects' }
      case 'run': return { title: `실행 #${id}` }
      case 'job': return { title: `Job · ${cut(data.jobs.find((x) => x.job?.id === dec(id))?.job?.name || dec(id), 22)}` }
      case 'jobs': return { title: 'Job' }
      case 'wf': return { title: `워크플로우 · ${cut(data.flows.find((x) => (x.flow?.id || x.id) === dec(id))?.flow?.name || dec(id), 22)}` }
      case 'flowedit': return { title: id ? `편집 · ${cut(dec(id), 20)}` : '새 워크플로우' }
      case 'flowrun': return { title: `워크플로우 실행 #${id}` }
      case 'flows': return { title: 'Workflows' }
      case 'settings': return { title: '설정' }
      default: return { title: cut(t.hash, 24) }
    }
  }
  let tabs = []
  try { tabs = JSON.parse(store.get('hftabs', '[]')).filter((t) => t && t.key && t.hash) } catch { tabs = [] }
  let active = null
  const saveTabs = () => store.set('hftabs', JSON.stringify(tabs.slice(0, 20)))
  function onRoute() {
    const hash = location.hash || '#live'
    const key = keyOf(hash)
    let t = tabs.find((x) => x.key === key)
    if (t) t.hash = hash
    else {
      t = { key, hash }
      const at = tabs.findIndex((x) => x.key === active)
      tabs.splice(at >= 0 ? at + 1 : tabs.length, 0, t)
      // 너무 많으면 오래 안 본 것부터 (지금 것은 두고)
      while (tabs.length > 14) tabs.splice(tabs.findIndex((x) => x.key !== key), 1)
    }
    active = key
    saveTabs()
    drawTabs()
    drawExplorer()
  }
  function closeTab(key) {
    const i = tabs.findIndex((x) => x.key === key)
    if (i < 0) return
    tabs.splice(i, 1)
    saveTabs()
    if (key === active) {
      const next = tabs[Math.min(i, tabs.length - 1)]
      active = null
      HF.go(next ? next.hash : '#live')
    } else drawTabs()
  }
  function step(n) {
    if (!tabs.length) return
    const i = Math.max(0, tabs.findIndex((x) => x.key === active))
    HF.go(tabs[(i + n + tabs.length) % tabs.length].hash)
  }
  let dragKey = null
  function drawTabs() {
    const bar = $('wb-tabs')
    if (!bar) return
    const sig = JSON.stringify([tabs.map((t) => [t.key, tabInfo(t)]), active])
    if (bar.dataset.sig === sig) return
    bar.dataset.sig = sig
    bar.replaceChildren(...tabs.map((t) => {
      const info = tabInfo(t)
      const on = t.key === active
      const el = h('div', { class: `wb-tab${on ? ' on' : ''}`, role: 'tab', 'aria-selected': on ? 'true' : 'false', tabindex: on ? '0' : '-1', title: info.title, draggable: 'true',
        onclick: (e) => { if (!e.target.closest('.wb-tx')) HF.go(t.hash) },
        onauxclick: (e) => { if (e.button === 1) { e.preventDefault(); closeTab(t.key) } },
        onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); HF.go(t.hash) } },
        ondragstart: (e) => { dragKey = t.key; e.dataTransfer.effectAllowed = 'move'; if (t.key.startsWith('session:')) e.dataTransfer.setData('text/x-hf-sid', t.key.slice(8)) },
        ondragover: (e) => { if (dragKey && dragKey !== t.key) { e.preventDefault(); el.classList.add('drop') } },
        ondragleave: () => el.classList.remove('drop'),
        ondrop: (e) => {
          el.classList.remove('drop')
          if (!dragKey || dragKey === t.key) return
          e.preventDefault()
          const from = tabs.findIndex((x) => x.key === dragKey)
          const [moved] = tabs.splice(from, 1)
          tabs.splice(tabs.findIndex((x) => x.key === t.key), 0, moved)
          dragKey = null
          saveTabs()
          bar.dataset.sig = ''
          drawTabs()
        },
        ondragend: () => { dragKey = null } },
        info.dot ? h('span', { class: `wb-tdot${info.live === false ? ' off' : ''}`, style: `--c:${info.dot}`, 'aria-hidden': 'true' }) : null,
        h('span', { class: 'wb-tt' }, info.title),
        info.sub ? h('span', { class: 'wb-tsub' }, info.sub) : null,
        h('button', { class: 'wb-tx', type: 'button', 'aria-label': `${info.title} 탭 닫기`, title: '닫기 (⌘W)', onclick: () => closeTab(t.key) }, '×'))
      return el
    }))
    // 고른 탭이 보이게 (scrollIntoView 는 창 전체를 움직일 수 있어 탭 줄만 옮긴다)
    const on = bar.querySelector('.wb-tab.on')
    if (on && (on.offsetLeft < bar.scrollLeft || on.offsetLeft + on.offsetWidth > bar.scrollLeft + bar.clientWidth)) bar.scrollLeft = on.offsetLeft - 40
  }

  // ── 탐색 나무 ──
  const open = (() => { try { return JSON.parse(store.get('hfexp', '{}')) } catch { return {} } })()
  const isOpen = (k, d = true) => (k in open ? open[k] : d)
  const toggle = (k, d) => { open[k] = !isOpen(k, d); store.set('hfexp', JSON.stringify(open)); expSig = ''; drawExplorer() }
  let expSig = ''
  const G = { work: ['일하는 중', 'work'], wait: ['답을 기다림', 'wait'], idle: ['쉬는 중', 'idle'], inner: ['하위 답 기다림', 'work'] }
  function drawExplorer() {
    const box = $('wb-exp')
    if (!box || document.body.classList.contains('noside')) return
    const live = data.sessions.filter((x) => x.live && x.kind !== 'auto')
    const closed = data.sessions.filter((x) => !x.live && x.kind !== 'auto').slice(0, 12)
    const sig = JSON.stringify([live.map((x) => [x.sid, x.title, x.name, x.agent, x.group, x.helper_of, x.model_name, x.waiting_on]), closed.map((x) => [x.sid, x.title]), data.projects, data.flows.map((f) => f.flow?.id || f.id), data.jobs.map((j) => j.job?.id), active, open])
    if (box.dataset.sig === sig && expSig) return
    box.dataset.sig = sig
    expSig = sig
    const curSid = active?.startsWith('session:') ? active.slice(8) : null
    const kids = {}
    for (const x of live) if (x.helper_of && live.some((o) => o.sid === x.helper_of.sid)) (kids[x.helper_of.sid] ||= []).push(x)
    const nested = new Set(Object.values(kids).flat().map((x) => x.sid))
    const rows = []
    const sessRow = (x, depth, seen) => {
      if (seen.has(x.sid)) return
      seen.add(x.sid)
      const g = x.waiting_on ? 'inner' : x.group
      const meta = x.helper_of ? (x.helper_of.auto ? `${x.helper_of.level}단계 · ${x.helper_of.role}` : `도우미 · ${x.helper_of.role}`) : (x.model_name || (x.agent === 'codex' ? 'Codex' : x.agent === 'agy' ? 'Antigravity' : x.agent === 'shell' ? '터미널' : ''))
      rows.push(h('a', { class: `wb-row${x.sid === curSid ? ' on' : ''}`, href: `#session-${x.sid}`, style: `--d:${depth}`, draggable: 'true', title: `${x.title || x.name || ''}${x.cwd ? `\n${HF.tilde(x.cwd)}` : ''}`,
        ondragstart: (e) => { e.dataTransfer.setData('text/x-hf-sid', x.sid); e.dataTransfer.effectAllowed = 'move' } },
        depth ? h('span', { class: 'wb-elbow', 'aria-hidden': 'true' }, '└') : null,
        h('span', { class: 'wb-agdot', style: `--c:${AG[x.agent || 'claude'] || AG.claude}`, 'aria-hidden': 'true' }),
        h('span', { class: 'wb-name' }, cut(x.title || x.name || x.sid.slice(0, 8), 40)),
        meta ? h('span', { class: 'wb-meta' }, meta) : null,
        h('span', { class: `wb-st g-${G[g]?.[1] || 'idle'}`, title: G[g]?.[0] || '', 'aria-label': G[g]?.[0] || '' })))
      for (const k of kids[x.sid] || []) sessRow(k, depth + 1, seen)
    }
    const sec = (k, label, count, body, d = true, extra = null) => {
      const on = isOpen(k, d)
      rows.push(h('div', { class: 'wb-sec' },
        h('button', { class: 'wb-sech', type: 'button', 'aria-expanded': String(on), onclick: () => toggle(k, d) }, h('span', { class: 'wb-caret', 'aria-hidden': 'true' }, on ? '▾' : '▸'), label, count != null ? h('span', { class: 'wb-cnt' }, String(count)) : null),
        extra))
      if (on) body()
    }
    sec('live', '열린 세션', live.length, () => {
      const seen = new Set()
      for (const x of live) if (!nested.has(x.sid)) sessRow(x, 0, seen)
      for (const x of live) if (!seen.has(x.sid)) sessRow(x, 0, seen)
      if (!live.length) rows.push(h('p', { class: 'wb-empty' }, '열린 세션이 없어요.'))
    }, true, h('button', { class: 'wb-secbtn', type: 'button', title: '새 세션 (⌘N)', 'aria-label': '새 세션', onclick: () => HFViews.sessions.newSession?.() }, '+'))
    sec('closed', '최근 끝난 세션', closed.length, () => { for (const x of closed) rows.push(h('a', { class: `wb-row calm${x.sid === curSid ? ' on' : ''}`, href: `#session-${x.sid}` }, h('span', { class: 'wb-agdot off', style: `--c:${AG[x.agent || 'claude'] || AG.claude}`, 'aria-hidden': 'true' }), h('span', { class: 'wb-name' }, cut(x.title || x.name || x.sid.slice(0, 8), 40)))) }, false)
    sec('proj', '프로젝트', data.projects.filter((p) => p.status !== 'archived').length, () => {
      for (const p of data.projects.filter((p) => p.status !== 'archived')) {
        rows.push(h('a', { class: `wb-row${active === `para:${p.id}` ? ' on' : ''}`, href: `#para-${p.id}` },
          h('span', { class: 'wb-ic', 'aria-hidden': 'true' }, '▣'), h('span', { class: 'wb-name' }, p.name)))
      }
    })
    sec('flows', '워크플로우 · Job', data.flows.length + data.jobs.length, () => {
      for (const f of data.flows) { const id = f.flow?.id || f.id; rows.push(h('a', { class: `wb-row${active === `wf:${id}` ? ' on' : ''}`, href: `#wf-${encodeURIComponent(id)}` }, h('span', { class: 'wb-ic', 'aria-hidden': 'true' }, '⇢'), h('span', { class: 'wb-name' }, f.flow?.name || id), f.flow?.schedule ? h('span', { class: 'wb-meta' }, f.flow.schedule) : null)) }
      for (const j of data.jobs) { const id = j.job?.id; rows.push(h('a', { class: `wb-row${active === `job:${id}` ? ' on' : ''}`, href: `#job-${encodeURIComponent(id)}` }, h('span', { class: 'wb-ic', 'aria-hidden': 'true' }, '▸'), h('span', { class: 'wb-name' }, j.job?.name || id), j.job?.schedule ? h('span', { class: 'wb-meta' }, j.job.schedule) : null)) }
      if (!data.flows.length && !data.jobs.length) rows.push(h('p', { class: 'wb-empty' }, '저장한 워크플로우·Job 이 없어요.'))
    })
    box.replaceChildren(h('div', { class: 'wb-exph' }, h('span', {}, '탐색'), h('span', { class: 'wb-exphb' },
      h('button', { class: 'btn quiet sm', type: 'button', title: '세션 프리셋 (하위 프리셋 포함)', onclick: () => HFViews.sessions.presets?.() }, '프리셋'),
      h('button', { class: 'btn ghost sm', type: 'button', onclick: () => HFViews.sessions.newSession?.() }, '+ 새 세션'))), h('div', { class: 'wb-tree' }, rows))
  }

  // ── 옆 묶음: 오른쪽에 나란히 여는 문서 (바뀐 내용 등). doc = {key, title, render(host), onclose?} ──
  const side = { docs: [], active: null }
  function sideDraw() {
    const g = $('wb-g2')
    if (!g) return
    g.hidden = !side.docs.length
    document.body.classList.toggle('wb-split', !!side.docs.length)
    $('wb-stabs').replaceChildren(...side.docs.map((d) => h('div', { class: `wb-tab${d.key === side.active ? ' on' : ''}`, role: 'tab', 'aria-selected': d.key === side.active ? 'true' : 'false', onclick: (e) => { if (!e.target.closest('.wb-tx')) { side.active = d.key; sideDraw(); d.render(sideHost(d)) } } },
      h('span', { class: 'wb-tt' }, d.title), h('button', { class: 'wb-tx', type: 'button', 'aria-label': `${d.title} 닫기`, onclick: () => sideClose(d.key) }, '×'))))
    const body = $('wb-sbody')
    for (const el of [...body.children]) el.hidden = el.dataset.key !== side.active
  }
  function sideHost(d) {
    const body = $('wb-sbody')
    let el = [...body.children].find((x) => x.dataset.key === d.key)
    if (!el) { el = h('div', { class: 'wb-sdoc', 'data-key': d.key }); body.append(el) }
    return el
  }
  function sideOpen(d) {
    const had = side.docs.find((x) => x.key === d.key)
    if (had) Object.assign(had, d)
    else side.docs.push(d)
    side.active = d.key
    sideDraw()
    const host = sideHost(d)
    d.render(host)
    return host
  }
  function sideClose(key) {
    const i = side.docs.findIndex((x) => x.key === key)
    if (i < 0) return
    const [d] = side.docs.splice(i, 1)
    d.onclose?.()
    $('wb-sbody').querySelector(`[data-key="${CSS.escape(key)}"]`)?.remove()
    if (side.active === key) side.active = side.docs[Math.max(0, i - 1)]?.key || null
    sideDraw()
    const cur = side.docs.find((x) => x.key === side.active)
    if (cur) cur.render(sideHost(cur))
  }

  // ── 아래 패널: 나를 기다리는 일 · 실행 기록 · 알림 ──
  let pane = store.get('hfpanel', 'wait')
  const notes = []
  function panelShow(p) {
    pane = p
    store.set('hfpanel', p)
    document.body.classList.remove('nopanel')
    store.set('hfnopanel', '')
    for (const b of document.querySelectorAll('.wb-ptabs [data-p]')) b.setAttribute('aria-selected', String(b.dataset.p === p))
    for (const v of document.querySelectorAll('.wb-pview')) v.hidden = v.dataset.p !== p
    if (p === 'note') { seenNotes = notes.length; drawNotes() }
    drawPanelToggle()
  }
  function panelToggle() {
    const off = !document.body.classList.contains('nopanel')
    document.body.classList.toggle('nopanel', off)
    store.set('hfnopanel', off ? '1' : '')
    drawPanelToggle()
  }
  const drawPanelToggle = () => { const b = $('wb-ptog'); if (b) b.textContent = document.body.classList.contains('nopanel') ? '펴기' : '접기' }
  function drawRuns() {
    const box = $('wb-runs')
    if (!box) return
    const runs = data.runs
    const sig = JSON.stringify(runs.map((r) => [r.id, r.status, r.ended_at]))
    if (box.dataset.sig === sig) return
    box.dataset.sig = sig
    const label = { running: '도는 중', success: '성공', failed: '실패', stopped: '멈춤', waiting: '기다림' }
    const when = (s) => { if (!s) return ''; const d = new Date(s * 1000); return `${d.getMonth() + 1}/${d.getDate()} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}` }
    box.replaceChildren(...(runs.length ? runs.map((r) => h('a', { class: `wb-run s-${r.status}`, href: `#run-${r.id}` },
      h('span', { class: 'wb-rdot', 'aria-hidden': 'true' }),
      h('span', { class: 'wb-name' }, `#${r.id} ${r.job_name || r.job_id}`),
      h('span', { class: 'wb-meta' }, `${label[r.status] || r.status} · ${when(r.ended_at || r.started_at)}`))) : [h('p', { class: 'wb-empty' }, '아직 실행한 것이 없어요.')]))
  }
  let seenNotes = 0
  function drawNotes() {
    const box = $('wb-notes')
    if (!box) return
    const n = notes.length - seenNotes
    const badge = $('wb-note-n')
    if (badge) { badge.hidden = n <= 0 || pane === 'note'; badge.textContent = String(n) }
    if (pane !== 'note') return
    box.replaceChildren(...(notes.length ? notes.slice(0, 60).map((x) => h('div', { class: 'wb-note' }, h('span', { class: 'wb-meta' }, x.at), h('span', {}, x.text))) : [h('p', { class: 'wb-empty' }, '알림이 없어요. 앱이 알려 준 말이 여기 쌓여요.')]))
  }
  // 앱이 띄우는 짧은 알림(toast)을 알림 칸에도 남긴다
  const toast0 = HF.toast
  HF.toast = (text, ...rest) => {
    const d = new Date()
    notes.unshift({ at: `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`, text: String(text) })
    if (notes.length > 200) notes.length = 200
    drawNotes()
    return toast0(text, ...rest)
  }

  // ── 상태 줄 ──
  function drawStatus() {
    const u = data.usage
    const pick = (a) => { const l = a?.limits || []; const w = l.find((x) => x.label === '이번 주') || l.find((x) => /주/.test(x.label)) || l[0]; return w ? Math.round(w.used) : null }
    const parts = u ? [['Claude', pick(u.claude)], ['Codex', pick(u.codex)], ['Antigravity', pick(u.antigravity)]].filter(([, v]) => v != null).map(([n, v]) => `${n} ${v}%`) : []
    const us = $('wbs-usage')
    if (us) { us.textContent = parts.join(' · '); us.title = '이번 주 쓴 양 (현황에서 자세히)' }
    const running = data.runs.filter((r) => r.status === 'running').length
    const jobs = $('wbs-jobs')
    if (jobs) { jobs.hidden = !running; jobs.textContent = `도는 Job ${running}` }
    const subs = data.sessions.filter((x) => x.live && x.helper_of?.auto).length
    const sb = $('wbs-subs')
    if (sb) { sb.hidden = !subs; sb.textContent = `하위 세션 ${subs}` }
    const n = Number($('waiting-count')?.hidden ? 0 : $('waiting-count')?.textContent || 0)
    const wb = $('wbs-wait')
    if (wb) { wb.hidden = !n; wb.textContent = `기다리는 일 ${n}` }
  }

  // ── 명령 팔레트 ──
  function commands() {
    const cur = active?.startsWith('session:') ? active.slice(8) : null
    const list = [
      { label: '빠른 열기: 세션·작업·프로젝트', keys: '⌘P', run: () => HFViews.find() },
      { label: '새 세션 시작', keys: '⌘N', run: () => HFViews.sessions.newSession?.() },
      { label: '세션 프리셋 (하위 프리셋 포함)', run: () => HFViews.sessions.presets?.() },
      { label: '화면: 현황', run: () => HF.go('#live') },
      { label: '화면: Tasks', run: () => HF.go('#tasks') },
      { label: '화면: Sessions', run: () => HF.go('#sessions') },
      { label: '화면: Workflows', run: () => HF.go('#flows') },
      { label: '화면: Job', run: () => HF.go('#jobs') },
      { label: '화면: Projects', run: () => HF.go('#para') },
      { label: '화면: 설정', keys: '⌘,', run: () => HF.go('#settings') },
      { label: '탭 닫기', keys: '⌘W', run: () => active && closeTab(active) },
      { label: '다른 탭 모두 닫기', run: () => { tabs = tabs.filter((t) => t.key === active); saveTabs(); drawTabs() } },
      { label: '다음 탭', keys: '⌃Tab', run: () => step(1) },
      { label: '이전 탭', keys: '⌃⇧Tab', run: () => step(-1) },
      { label: '탐색 보이기/숨기기', keys: '⌘B', run: toggleExplorer },
      { label: '아래 패널 접기/펴기', keys: '⌃`', run: panelToggle },
      { label: '아래 패널: 나를 기다리는 일', run: () => panelShow('wait') },
      { label: '아래 패널: 실행 기록', run: () => panelShow('runs') },
      { label: '아래 패널: 알림', run: () => panelShow('note') },
      { label: '테마 바꾸기 (밝게 · 어둡게 · 시스템)', run: nextTheme },
      { label: '테마: 어둡게', run: () => applyTheme('dark') },
      { label: '테마: 밝게', run: () => applyTheme('light') },
      { label: '옆 묶음 닫기', run: () => { for (const d of [...side.docs]) sideClose(d.key) } },
    ]
    if (cur) {
      list.splice(2, 0,
        { label: '이 세션의 바뀐 내용 (옆에 열기)', run: () => HFViews.sessions.diff?.(cur) },
        { label: '이 세션을 새 창으로', run: () => window.open(`${location.origin}/?solo=1#session-${cur}`, `hf-${cur}`, 'popup,width=1000,height=720') })
    }
    for (const x of data.sessions.filter((s) => s.live && s.kind !== 'auto').slice(0, 20)) list.push({ label: `세션 열기: ${cut(x.title || x.name || x.sid.slice(0, 8), 40)}`, hint: x.helper_of?.auto ? `${x.helper_of.level}단계 하위` : '', run: () => HF.go(`#session-${x.sid}`) })
    return list
  }
  let pal = null
  function openPalette() {
    if (!pal) {
      const input = h('input', { id: 'wb-pq', class: 'wb-pq', placeholder: '명령 찾기', autocomplete: 'off', 'aria-label': '명령 찾기' })
      const list = h('div', { class: 'wb-plist', role: 'listbox', 'aria-label': '명령' })
      const dlg = h('dialog', { class: 'wb-pal', 'aria-label': '명령 팔레트' }, h('div', { class: 'wb-pin' }, h('span', { 'aria-hidden': 'true' }, '>'), input), list, h('div', { class: 'wb-pfoot' }, h('span', {}, '↑↓ 고르기'), h('span', {}, 'Enter 실행'), h('span', {}, 'Esc 닫기'), h('span', { class: 'grow' }), h('span', {}, '⌘P 는 이름으로 열기')))
      document.body.append(dlg)
      pal = { dlg, input, list, i: 0, items: [] }
      const run = (c) => { dlg.close(); setTimeout(() => c.run(), 0) }
      const draw = () => {
        const q = input.value.trim().toLowerCase()
        const all = commands()
        // 글자를 차례로 담고 있으면 (띄어 써도) 맞는 것으로
        const hit = (s) => { s = s.toLowerCase(); if (!q) return true; if (s.includes(q)) return true; let k = 0; for (const ch of s) if (ch === q[k]) k += 1; return k >= q.replace(/\s+/g, '').length && q.replace(/\s+/g, '').split('').every((c) => s.includes(c)) }
        pal.items = all.filter((c) => hit(`${c.label} ${c.hint || ''}`)).slice(0, 40)
        pal.i = Math.min(pal.i, Math.max(0, pal.items.length - 1))
        list.replaceChildren(...(pal.items.length ? pal.items.map((c, j) => h('div', { class: `wb-pitem${j === pal.i ? ' on' : ''}`, role: 'option', 'aria-selected': j === pal.i ? 'true' : 'false', onmousemove: () => { if (pal.i !== j) { pal.i = j; draw() } }, onclick: () => run(c) },
          h('span', { class: 'grow' }, c.label, c.hint ? h('span', { class: 'wb-meta' }, ` ${c.hint}`) : null), c.keys ? h('kbd', {}, c.keys) : null)) : [h('p', { class: 'wb-empty' }, '맞는 명령이 없어요.')]))
        const on = list.querySelector('.on')
        if (on && (on.offsetTop < list.scrollTop || on.offsetTop + on.offsetHeight > list.scrollTop + list.clientHeight)) list.scrollTop = on.offsetTop - 40
      }
      pal.draw = draw
      input.addEventListener('input', () => { pal.i = 0; draw() })
      input.addEventListener('keydown', (e) => {
        if (e.isComposing || e.keyCode === 229) return
        if (e.key === 'ArrowDown') { e.preventDefault(); pal.i = Math.min(pal.items.length - 1, pal.i + 1); draw() }
        else if (e.key === 'ArrowUp') { e.preventDefault(); pal.i = Math.max(0, pal.i - 1); draw() }
        else if (e.key === 'Enter') { e.preventDefault(); if (pal.items[pal.i]) run(pal.items[pal.i]) }
        else if (e.key === 'Escape') { e.preventDefault(); dlg.close() }
      })
      dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close() })
    }
    pal.input.value = ''
    pal.i = 0
    pal.draw()
    pal.dlg.showModal()
    pal.input.focus()
  }

  function toggleExplorer() {
    $('side-close')?.click()
    expSig = ''
    drawExplorer()
  }

  // ── 단축키 ──
  const typing = (e) => { const t = e.target; return t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName) || t.closest?.('.xterm')) }
  document.addEventListener('keydown', (e) => {
    if (e.defaultPrevented || e.isComposing) return
    const mod = e.metaKey || e.ctrlKey
    const k = e.key.toLowerCase()
    if (mod && e.shiftKey && k === 'p') { e.preventDefault(); openPalette(); return }
    if (mod && !e.shiftKey && k === 'p') { e.preventDefault(); HFViews.find(); return }
    if (e.ctrlKey && (e.key === '`' || e.code === 'Backquote')) { e.preventDefault(); panelToggle(); return }
    if (e.ctrlKey && e.key === 'Tab') { e.preventDefault(); step(e.shiftKey ? -1 : 1); return }
    if (document.querySelector('dialog[open]')) return
    if (e.metaKey && !e.shiftKey && k === 'b' && !typing(e)) { e.preventDefault(); toggleExplorer(); return }
    if (e.metaKey && !e.shiftKey && k === 'w') { e.preventDefault(); if (active) closeTab(active); return }
    if (e.metaKey && !e.shiftKey && k === 'n' && !typing(e)) { e.preventDefault(); HFViews.sessions.newSession?.(); return }
    if (e.metaKey && e.key === ',') { e.preventDefault(); HF.go('#settings'); return }
    if (e.metaKey && /^[1-9]$/.test(e.key) && !typing(e)) { e.preventDefault(); const t = tabs[Number(e.key) - 1]; if (t) HF.go(t.hash) }
  }, true)

  // ── 묶기 ──
  function drawAll() { drawTabs(); drawExplorer(); drawRuns(); drawStatus() }
  $('wb-open')?.addEventListener('click', () => HFViews.find())
  $('wb-cmd')?.addEventListener('click', openPalette)
  $('wbs-cmd')?.addEventListener('click', openPalette)
  $('wbs-theme')?.addEventListener('click', nextTheme)
  $('wbs-wait')?.addEventListener('click', () => panelShow('wait'))
  $('wb-ptog')?.addEventListener('click', panelToggle)
  for (const b of document.querySelectorAll('.wb-ptabs [data-p]')) b.addEventListener('click', () => panelShow(b.dataset.p))
  $('side-close')?.addEventListener('click', () => setTimeout(() => { expSig = ''; drawExplorer() }, 0))
  if (store.get('hfnopanel', '') === '1') document.body.classList.add('nopanel')
  panelShow(pane)
  if (store.get('hfnopanel', '') === '1') { document.body.classList.add('nopanel'); drawPanelToggle() }
  // 기다리는 일 수가 바뀌면 상태 줄에도
  const wc = $('waiting-count')
  if (wc) new MutationObserver(drawStatus).observe(wc, { attributes: true, childList: true, characterData: true, subtree: true })
  window.addEventListener('hashchange', onRoute)
  onRoute()
  loadFast()
  loadSlow()
  setInterval(loadFast, 3000)
  setInterval(loadSlow, 15000)

  // Mac 앱 메뉴 막대가 부른다 (app/src/main.rs 의 메뉴 → 이 이름들)
  return {
    side: { open: sideOpen, close: sideClose, has: (key) => side.docs.some((d) => d.key === key) },
    palette: openPalette, panel: panelShow, theme: applyTheme,
    menu(id) {
      const run = { palette: openPalette, open: () => HFViews.find(), explorer: toggleExplorer, panel: panelToggle, theme: nextTheme, close: () => active && closeTab(active), newSession: () => HFViews.sessions.newSession?.(), settings: () => HF.go('#settings'), next: () => step(1), prev: () => step(-1) }[id]
      if (run) run()
    },
  }
})()
