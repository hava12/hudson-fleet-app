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
  // Mac 앱 창 표시 (머리 스크립트에서 못 잡았을 때도): 맨 위 줄이 창 제목 막대 자리
  if (window.__TAURI__) document.documentElement.classList.add('tauri')
  const cut = (s, n) => { s = String(s || ''); return s.length > n ? `${s.slice(0, n - 1)}…` : s }
  const AG = { claude: '#d97757', codex: '#10a37f', agy: '#4285f4', shell: '#8a8f97' }
  // 작은 아이콘 (탭·탐색 줄): 아이콘 줄과 같은 그림
  const ICONS = {
    live: '<rect x="3" y="3" width="7" height="9" rx="1.5"/><rect x="14" y="3" width="7" height="5" rx="1.5"/><rect x="14" y="12" width="7" height="9" rx="1.5"/><rect x="3" y="16" width="7" height="5" rx="1.5"/>',
    tasks: '<path d="M10 6h10M10 12h10M10 18h10"/><path d="M3.5 6l1.6 1.6L8 4.8"/><path d="M3.5 12l1.6 1.6L8 10.8"/><path d="M3.5 18l1.6 1.6L8 16.8"/>',
    flows: '<rect x="3" y="3" width="8" height="8" rx="2"/><path d="M7 11v4a2 2 0 0 0 2 2h4"/><rect x="13" y="13" width="8" height="8" rx="2"/>',
    para: '<path d="M3 7.5A2.5 2.5 0 0 1 5.5 5H10l2 2.5h6.5A2.5 2.5 0 0 1 21 10v7.5a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5z"/>',
    settings: '<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>',
    run: '<rect x="3" y="3" width="18" height="18" rx="4"/><path d="M10 8.5l5 3.5-5 3.5z"/>',
    job: '<rect x="3" y="3" width="18" height="18" rx="4"/><path d="M10 8.5l5 3.5-5 3.5z"/>',
    search: '<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/>',
    sessions: '<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M7 10l3 2.5L7 15"/><path d="M12.5 15H17"/>',
  }
  const icon = (k, size = 14) => {
    const el = HF.s('svg', { width: size, height: size, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', 'stroke-width': 1.9, 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': 'true', class: 'wb-svg' })
    el.innerHTML = ICONS[k] || ''
    return el
  }

  // ── 테마: 시스템 · 밝게 · 어둡게 ──
  // 처음엔 밝게 (다크는 고를 때만, 시스템은 macOS 설정을 따름)
  // 처음(고른 적 없을 때)은 어둡게
  const THEMES = [['dark', '어둡게'], ['light', '밝게'], ['', '시스템']]
  function applyTheme(t) {
    if (t) document.documentElement.dataset.theme = t
    else delete document.documentElement.dataset.theme
    store.set('hftheme', t)
    const b = $('wbs-theme')
    if (b) b.textContent = `테마 ${THEMES.find((x) => x[0] === t)?.[1] || '시스템'}`
  }
  const nextTheme = () => { const i = THEMES.findIndex((x) => x[0] === store.get('hftheme', 'dark')); applyTheme(THEMES[(i + 1) % THEMES.length][0]) }
  applyTheme(store.get('hftheme', 'dark'))
  // 혼자 띄운 창·네이티브 앱 칸 안에는 옆 묶음이 없다: side 를 주지 않아 바뀐 내용 같은 것은 창(dialog)으로 연다
  if (solo) return { sideHas: () => false }
  // 네이티브 앱의 칸 안 (?embed=1): 틀은 앱이 그린다. 세션·다른 화면으로 가는 길은 앱에 넘겨 앱의 탭으로 연다
  if (document.documentElement.classList.contains('embed')) {
    document.body.classList.add('embed')
    const native = window.webkit?.messageHandlers?.hf
    const base = location.hash
    window.addEventListener('hashchange', (e) => {
      const to = location.hash
      const kind = (x) => (x.match(/^#(sessions?-|session-|para|tasks?|flows?|flow-|wf-|jobs?|job-|run-|settings|live)/)?.[1] || '').replace(/-$/, '').replace(/s$/, '')
      const toSession = /^#sessions?-[0-9a-f-]{36}$/.test(to)
      if (native && (toSession || kind(to) !== kind(base))) {
        native.postMessage({ open: to })
        history.replaceState(null, '', e.oldURL.slice(e.oldURL.indexOf('#')) || base)
      }
    })
    // 세션 탭 머리줄(?head): 높이를 앱에 알리고, 창(dialog)이 뜨면 칸 전체를 덮게 하고, 알림 글은 앱이 보인다
    // 세션 탭 본문(?body): 알림 글은 앱이 머리줄 아래에 보인다
    if (native && document.documentElement.classList.contains('embedbody')) {
      const t = $('toast')
      if (t) new MutationObserver(() => { if (!t.hidden && t.textContent) native.postMessage({ toast: t.textContent }) }).observe(t, { attributes: true, childList: true, characterData: true, subtree: true })
    }
    if (native && document.documentElement.classList.contains('embedhead')) {
      const chat = $('sess-chat')
      let last = ''
      // 칸은 창 높이만큼 늘어나므로 칸이 아니라 안의 내용(머리줄·도우미 줄)의 아래 끝을 잰다.
      // 앱의 한 줄 머리줄에 쓰는 것도 함께: 고친 파일 수·안 본 수, 도우미 연결 수, 진행 중인 부탁 수
      const report = () => {
        const kids = chat ? [...chat.children].filter((c) => c.getClientRects().length) : []
        const height = kids.length ? Math.ceil(Math.max(...kids.map((c) => c.getBoundingClientRect().bottom))) + 1 : 0
        const f = chat?.querySelector('[data-act=files]')
        const info = { height, files: f ? Number(f.dataset.total) || 0 : 0, unseen: f ? Number(f.dataset.unseen) || 0 : 0, links: chat ? chat.querySelectorAll('.shchip').length : 0, asks: chat ? chat.querySelectorAll('.shask:not(.s-done):not(.s-failed):not(.s-cancelled)').length : 0, acts: chat ? [...chat.querySelectorAll('[data-act]')].map((b) => b.dataset.act) : [] }
        const sig = JSON.stringify(info)
        if (sig !== last) { last = sig; native.postMessage(info) }
      }
      // 앱의 한 줄 머리줄 단추가 부르는 것: 숨은 머리줄의 같은 단추를 누른다
      window.hfAct = (a) => { const b = chat?.querySelector(`[data-act="${a}"]`); if (b) { b.click(); return true } return false }
      if (chat) {
        const ro = new ResizeObserver(report)
        const watch = () => { ro.disconnect(); for (const c of chat.children) ro.observe(c); report() }
        new MutationObserver(watch).observe(chat, { childList: true })
        watch()
      }
      setInterval(report, 1500)
      // 창을 띄우는 동안은 창만 보이게 (머리줄·바탕을 숨겨 뒤의 터미널이 비쳐 보인다): html.hfcover
      const anyOpen = () => [...document.querySelectorAll('dialog')].some((d) => d.open)
      const showModal = HTMLDialogElement.prototype.showModal
      HTMLDialogElement.prototype.showModal = function () { document.documentElement.classList.add('hfcover'); native.postMessage({ cover: true }); return showModal.call(this) }
      document.addEventListener('close', () => setTimeout(() => { const on = anyOpen(); document.documentElement.classList.toggle('hfcover', on); native.postMessage({ cover: on }) }, 0), true)
      const t = $('toast')
      if (t) new MutationObserver(() => { if (!t.hidden && t.textContent) native.postMessage({ toast: t.textContent }) }).observe(t, { attributes: true, childList: true, characterData: true, subtree: true })
    }
    return { sideHas: () => false, embed: true }
  }

  // ── 데이터: 세션은 3초마다, 나머지는 15초마다 ──
  const data = { sessions: [], projects: [], flows: [], jobs: [], runs: [], usage: null }
  const get = async (path) => { try { return await HF.api(path) } catch { return null } }
  async function loadFast() {
    const [s, r] = await Promise.all([get('/api/sessions'), get('/api/runs?limit=12')])
    if (Array.isArray(s)) data.sessions = s
    if (r?.runs) data.runs = r.runs
    drawAll()
  }
  // 사용량은 느릴 수 있어 따로 (프로젝트 이름이 사용량을 기다리지 않게)
  async function loadSlow() {
    get('/api/usage').then((u) => { if (u) { data.usage = u; drawStatus() } })
    const [p, f, j] = await Promise.all([get('/api/projects'), get('/api/flows'), get('/api/jobs')])
    if (Array.isArray(p)) data.projects = p
    if (f?.flows) data.flows = f.flows
    if (j?.jobs) data.jobs = j.jobs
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
    if (/^#presets/.test(hash)) return 'presets'
    if (hash === '#extensions') return 'extensions'
    if (hash === '#github') return 'github'
    return hash.slice(1)
  }
  function tabInfo(t) {
    const [kind, id] = t.key.split(/:(.*)/s)
    const dec = (x) => { try { return decodeURIComponent(x) } catch { return x } }
    switch (kind) {
      case 'live': return { title: '현황', icon: 'live' }
      case 'tasks': return { title: t.hash.match(/-(\d+)$/) ? `작업 #${t.hash.match(/-(\d+)$/)[1]}` : 'Tasks', icon: 'tasks' }
      case 'sessions': return { title: 'Sessions', icon: 'sessions' }
      case 'session': {
        const x = data.sessions.find((s) => s.sid === id)
        const name = x ? (x.title || x.name || id.slice(0, 8)) : id.slice(0, 8)
        return { title: cut(name, 28), dot: AG[x?.agent || 'claude'], sub: x?.helper_of?.auto ? `${x.helper_of.level}단계` : '', live: x?.live, group: x?.group }
      }
      case 'para': return { title: id ? (data.projects.find((p) => String(p.id) === id)?.name || `프로젝트 #${id}`) : 'Projects', icon: 'para' }
      case 'run': return { title: `실행 #${id}`, icon: 'run' }
      case 'job': return { title: `Job · ${cut(data.jobs.find((x) => x.job?.id === dec(id))?.job?.name || dec(id), 22)}`, icon: 'job' }
      case 'jobs': return { title: 'Job', icon: 'job' }
      case 'wf': return { title: `워크플로우 · ${cut(data.flows.find((x) => (x.flow?.id || x.id) === dec(id))?.flow?.name || dec(id), 22)}`, icon: 'flows' }
      case 'flowedit': return { title: id ? `편집 · ${cut(dec(id), 20)}` : '새 워크플로우', icon: 'flows' }
      case 'flowrun': return { title: `워크플로우 실행 #${id}`, icon: 'flows' }
      case 'flows': return { title: 'Workflows', icon: 'flows' }
      case 'settings': return { title: '설정', icon: 'settings' }
      case 'presets': return { title: '프리셋', icon: 'settings' }
      case 'extensions': return { title: '확장', icon: 'settings' }
      case 'github': return { title: 'GitHub', icon: 'flows' }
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
    const vw = viewOf(hash).view
    for (const d of side.docs.filter((x) => x.view && x.view === vw)) sideClose(d.key)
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
  // ⌘1~8 은 그 번째 탭, ⌘9 는 마지막 탭 (브라우저·IDE 처럼)
  function goTab(n) {
    const t = n === 9 ? tabs[tabs.length - 1] : tabs[n - 1]
    if (t) HF.go(t.hash)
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
      const el = h('div', { class: `wb-tab${on ? ' on' : ''}`, role: 'tab', 'aria-selected': on ? 'true' : 'false', tabindex: on ? '0' : '-1', 'data-hover': `tab:${t.key}`, draggable: 'true',
        onclick: (e) => { if (!e.target.closest('.wb-tx')) HF.go(t.hash) },
        onauxclick: (e) => { if (e.button === 1) { e.preventDefault(); closeTab(t.key) } },
        onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); HF.go(t.hash) } },
        ondragstart: (e) => { dragKey = t.key; e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/x-hf-hash', t.hash); if (t.key.startsWith('session:')) e.dataTransfer.setData('text/x-hf-sid', t.key.slice(8)); dropOn() },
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
        ondragend: () => { dragKey = null; dropOff() } },
        info.dot ? h('span', { class: `wb-tdot${info.live === false ? ' off' : ''}`, style: `--c:${info.dot}`, 'aria-hidden': 'true' }) : info.icon ? icon(info.icon, 13) : null,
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
      rows.push(h('a', { class: `wb-row${x.sid === curSid ? ' on' : ''}`, href: `#session-${x.sid}`, style: `--d:${depth}`, draggable: 'true', 'data-hover': `session:${x.sid}`,
        ondragstart: (e) => { e.dataTransfer.setData('text/x-hf-sid', x.sid); e.dataTransfer.setData('text/x-hf-hash', `#session-${x.sid}`); e.dataTransfer.effectAllowed = 'move'; dropOn() }, ondragend: () => dropOff() },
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
        h('button', { class: 'wb-sech', type: 'button', 'aria-expanded': String(on), onclick: () => toggle(k, d) }, h('span', { class: 'wb-caret', 'aria-hidden': 'true' }, HF.icon(on ? 'down' : 'right', 11)), label, count != null ? h('span', { class: 'wb-cnt' }, String(count)) : null),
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
        rows.push(h('a', { class: `wb-row${active === `para:${p.id}` ? ' on' : ''}`, href: `#para-${p.id}`, draggable: 'true', title: `${p.name} — 끌어서 화면 오른쪽에 놓으면 나란히 봐요`, ondragstart: (e) => { e.dataTransfer.setData('text/x-hf-hash', `#para-${p.id}`); dropOn() }, ondragend: () => dropOff() },
          icon('para'), h('span', { class: 'wb-name' }, p.name)))
      }
    })
    sec('flows', '워크플로우 · Job', data.flows.length + data.jobs.length, () => {
      for (const f of data.flows) { const id = f.flow?.id || f.id; rows.push(h('a', { class: `wb-row${active === `wf:${id}` ? ' on' : ''}`, href: `#wf-${encodeURIComponent(id)}` }, icon('flows'), h('span', { class: 'wb-name' }, f.flow?.name || id), f.flow?.schedule ? h('span', { class: 'wb-meta' }, f.flow.schedule) : null)) }
      for (const j of data.jobs) { const id = j.job?.id; rows.push(h('a', { class: `wb-row${active === `job:${id}` ? ' on' : ''}`, href: `#job-${encodeURIComponent(id)}` }, icon('job'), h('span', { class: 'wb-name' }, j.job?.name || id), j.job?.schedule ? h('span', { class: 'wb-meta' }, j.job.schedule) : null)) }
      if (!data.flows.length && !data.jobs.length) rows.push(h('p', { class: 'wb-empty' }, '저장한 워크플로우·Job 이 없어요.'))
    })
    box.replaceChildren(h('div', { class: 'wb-exph' }, h('span', {}, '탐색'), h('span', { class: 'wb-exphb' },
      h('button', { class: 'btn quiet sm wb-find', type: 'button', title: '이름으로 열기 (⌘P)', 'aria-label': '이름으로 열기', onclick: () => HFViews.find() }, icon('search', 15)),
      h('button', { class: 'btn quiet sm wb-wide', type: 'button', title: '세션 프리셋 (하위 프리셋 포함)', onclick: () => HFViews.sessions.presets?.() }, '프리셋'),
      h('button', { class: 'btn ghost sm', type: 'button', title: '새 세션 (⌘N)', onclick: () => HFViews.sessions.newSession?.() }, '+', h('span', { class: 'wb-wide' }, ' 새 세션')))), h('div', { class: 'wb-tree' }, rows))
  }

  // ── 옆 묶음: 오른쪽에 나란히 여는 문서 (바뀐 내용 등). doc = {key, title, render(host), onclose?} ──
  const side = { docs: [], active: null }
  function sideDraw() {
    const g = $('wb-g2')
    if (!g) return
    g.hidden = !side.docs.length
    const ss = $('wb-sash-side')
    if (ss) ss.hidden = g.hidden
    document.body.classList.toggle('wb-split', !!side.docs.length)
    $('wb-stabs').replaceChildren(...side.docs.map((d) => h('div', { class: `wb-tab${d.key === side.active ? ' on' : ''}`, role: 'tab', 'aria-selected': d.key === side.active ? 'true' : 'false', draggable: d.hash ? 'true' : null, title: d.hash ? '끌어서 가운데에 놓으면 가운데로 옮겨요' : null,
      ondragstart: (e) => { if (d.hash) { e.dataTransfer.setData('text/x-hf-hash', d.hash); dropOn() } }, ondragend: () => dropOff(),
      onclick: (e) => { if (!e.target.closest('.wb-tx')) { side.active = d.key; sideDraw(); d.render(sideHost(d)) } } },
      h('span', { class: 'wb-tt' }, d.title), h('button', { class: 'wb-tx', type: 'button', 'aria-label': `${d.title} 닫기`, onclick: () => sideClose(d.key) }, '×'))))
    const body = $('wb-sbody')
    for (const el of [...body.children]) el.hidden = el.dataset.key !== side.active
    for (const d of side.docs) if (d.view && d.key !== side.active) d.onhide?.()
  }
  function sideHost(d) {
    const body = $('wb-sbody')
    let el = [...body.children].find((x) => x.dataset.key === d.key)
    if (!el) { el = h('div', { class: 'wb-sdoc', 'data-key': d.key }); body.append(el) }
    return el
  }
  function sideOpen(d) {
    if (!side.docs.length && !d.view) sideDir('right')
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

  // ── 화면을 옆 묶음으로: 현황·Tasks·Projects·설정은 그 화면을 오른쪽으로 옮겨 나란히 본다 (화면은 하나뿐이라 옮김) ──
  const SIDE_VIEWS = { live: 'live', tasks: 'tasks', para: 'para', settings: 'settings' }
  function viewOf(hash) {
    let m
    if (!hash || hash === '#live' || /^#assign-/.test(hash)) return { view: 'live', param: (m = hash?.match(/^#assign-(\d+)$/)) ? Number(m[1]) : null }
    if ((m = hash.match(/^#tasks?(?:-(\d+))?$/))) return { view: 'tasks', param: m[1] ? Number(m[1]) : null }
    if ((m = hash.match(/^#para(?:-(\d+))?$/))) return { view: 'para', param: m[1] ? Number(m[1]) : null }
    if (hash === '#settings') return { view: 'settings', param: null }
    if ((m = hash.match(/^#sessions?-([0-9a-f-]{36})$/))) return { view: 'sessions', sid: m[1] }
    if (/^#sessions?$/.test(hash)) return { view: 'sessions' }
    return { view: 'other' }
  }
  const sideViewDoc = () => side.docs.find((d) => d.view && d.key === side.active)
  function sideHas(view) { return side.docs.some((d) => d.view === view && d.key === side.active) }
  function viewBack(view) {
    const el = $(`view-${view}`)
    const main = document.querySelector('#wb-g1 .main')
    if (el && main && el.parentElement !== main) { main.append(el); el.hidden = keyOf(location.hash).split(':')[0] !== view && viewOf(location.hash).view !== view }
  }
  // 옆 묶음 자리: 오른쪽(기본) 또는 아래
  function sideDir(dir) {
    const sp = document.querySelector('.wb-split')
    if (sp) sp.classList.toggle('down', dir === 'down')
  }
  function openViewSide(hash, dir = 'right') {
    const v = viewOf(hash)
    if (!SIDE_VIEWS[v.view]) return false
    sideDir(dir)
    const key = keyOf(hash)
    // 지금 가운데에 보이는 화면이면 가운데는 앞 탭으로 비킨다
    if (viewOf(location.hash).view === v.view) {
      const i = tabs.findIndex((x) => x.key === active)
      const next = tabs.filter((x) => viewOf(x.hash).view !== v.view)[0]
      tabs = tabs.filter((x) => x.key !== key)
      saveTabs()
      active = null
      HF.go(next ? next.hash : '#sessions')
      void i
    } else { tabs = tabs.filter((x) => x.key !== key); saveTabs(); drawTabs() }
    for (const d of side.docs.filter((x) => x.view === v.view)) sideClose(d.key)
    sideOpen({ key, view: v.view, hash, title: tabInfo({ key, hash }).title, render: (host) => {
      const el = $(`view-${v.view}`)
      if (el && el.parentElement !== host) host.append(el)
      if (el) el.hidden = false
      HFViews[v.view]?.tick?.(v.param)
    }, onhide: () => viewBack(v.view), onclose: () => viewBack(v.view) })
    return true
  }
  // 옆 묶음의 화면은 따로 새로 읽는다 (app.js 의 2초 읽기는 가운데 화면만)
  setInterval(() => { if (window.hfPaused) return; const d = sideViewDoc(); if (d) HFViews[d.view]?.tick?.(viewOf(d.hash).param) }, 2500)

  // ── 끌어서 나누기: 탭·탐색 줄을 끌면 가운데에 놓을 곳(오른쪽·아래·그 자리)이 보인다 ──
  let drop = null
  function dropOn() {
    if (drop) return
    const g1 = $('wb-g1')
    if (!g1) return
    // 여러 칸 보기에서는 칸마다 놓을 수 있으니(그 칸에 그 세션) 덮지 않는다
    if (viewOf(location.hash).view === 'sessions' && HFViews.sessions.multi?.()) return
    const zone = (k, label) => h('div', { class: `wb-dz wb-dz-${k}`, 'data-z': k }, h('span', {}, label))
    drop = h('div', { class: 'wb-drop', 'aria-hidden': 'true' }, zone('center', '여기서 열기'), zone('right', '오른쪽에 나란히'), zone('down', '아래에 나란히'))
    g1.append(drop)
    const pick = (e) => {
      const r = g1.getBoundingClientRect()
      const x = (e.clientX - r.left) / r.width, y = (e.clientY - r.top) / r.height
      return x > 0.62 ? 'right' : y > 0.62 ? 'down' : 'center'
    }
    drop.addEventListener('dragover', (e) => { e.preventDefault(); e.dataTransfer.dropEffect = 'move'; const z = pick(e); for (const el of drop.children) el.classList.toggle('on', el.dataset.z === z) })
    drop.addEventListener('dragleave', (e) => { if (!drop.contains(e.relatedTarget)) for (const el of drop.children) el.classList.remove('on') })
    drop.addEventListener('drop', (e) => {
      e.preventDefault()
      const z = pick(e)
      const hash = e.dataTransfer.getData('text/x-hf-hash')
      const sid = e.dataTransfer.getData('text/x-hf-sid')
      dropOff()
      if (hash || sid) dropped(hash || `#session-${sid}`, z)
    })
    // 탭 줄 위에서는 순서 바꾸기가 먼저 (놓을 곳은 그 아래만)
  }
  function dropOff() { drop?.remove(); drop = null }
  function dropped(hash, z) {
    const v = viewOf(hash)
    const here = viewOf(location.hash)
    if (z === 'center') { HF.go(hash); return }
    if (v.view === 'sessions' && v.sid) {
      if (here.view === 'sessions' && here.sid) { HFViews.sessions.split(v.sid, z); return }
      // 다른 화면을 보고 있으면 그 화면을 오른쪽에 두고 세션을 가운데에
      if (SIDE_VIEWS[here.view]) { const cur = location.hash; HF.go(hash); setTimeout(() => openViewSide(cur, z), 50); return }
      HF.go(hash)
      return
    }
    if (!openViewSide(hash, z)) { HF.go(hash); HF.toast('이 화면은 아직 옆에 나란히 열 수 없어요. 여기에 열었어요') }
  }

  // ── 올리면 자세히: data-hover 는 자세히 카드, title 은 짧은 말풍선 (앱 창에서는 기본 말풍선이 늦거나 안 떠서 직접 그린다) ──
  let tip = null, tipT = 0, tipFor = null
  const when = (sec) => { if (!sec) return ''; const d = new Date(sec * 1000); return `${d.getMonth() + 1}/${d.getDate()} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}` }
  const ago = (sec) => { if (!sec) return ''; const m = Math.max(0, Math.round((Date.now() / 1000 - sec) / 60)); return m < 1 ? '방금' : m < 60 ? `${m}분 전` : m < 1440 ? `${Math.round(m / 60)}시간 전` : `${Math.round(m / 1440)}일 전` }
  function hoverCard(key) {
    const [kind, id] = key.split(/:(.*)/s)
    const row = (k, v) => (v ? h('div', { class: 'hc-row' }, h('span', { class: 'hc-k' }, k), h('span', { class: 'hc-v' }, v)) : null)
    if (kind === 'session' || (kind === 'tab' && id.startsWith('session:'))) {
      const sid = kind === 'session' ? id : id.slice(8)
      const x = data.sessions.find((s) => s.sid === sid)
      if (!x) return null
      const G2 = { work: '일하는 중', wait: '답을 기다림', idle: '쉬는 중', closed: '끝남' }
      const agent = x.agent === 'codex' ? 'Codex' : x.agent === 'agy' ? 'Antigravity' : x.agent === 'shell' ? '터미널' : 'Claude Code'
      return [h('div', { class: 'hc-title' }, h('span', { class: 'wb-agdot', style: `--c:${AG[x.agent || 'claude'] || AG.claude}` }), h('b', {}, x.title || x.name || sid.slice(0, 8))),
        row('상태', [x.live ? (x.waiting_on ? `하위·도우미 답 기다림 (${x.waiting_on.role})` : G2[x.group] || x.group) : '끝남', x.serving ? ` · ${x.serving.owner} 의 부탁 처리 중` : ''].join('')),
        row('에이전트', [agent, x.model_name].filter(Boolean).join(' · ')),
        row('단계', x.helper_of ? (x.helper_of.auto ? `${x.helper_of.level}단계 하위 · ${x.helper_of.role}` : `도우미 · ${x.helper_of.role}`) : x.helpers ? `${x.helpers_auto ? '하위' : '도우미'} ${x.helpers}개를 둠` : ''),
        row('worktree', x.workspace ? `worktree로 작업 (원래 ${HF.tilde(x.workspace.origin)})` : ''),
        row('폴더', x.cwd ? HF.tilde(x.cwd) : ''),
        row('어디서', x.live ? (x.term ? '앱 터미널' : x.app || (x.kind === 'background' ? '뒤에서' : '')) : ago(x.last)),
        h('div', { class: 'hc-foot' }, '누르면 탭으로 · 끌어서 화면 오른쪽·아래에 놓으면 나란히')]
    }
    if (kind === 'tab') {
      const t = tabs.find((x) => x.key === id)
      if (!t) return null
      const info = tabInfo(t)
      return [h('div', { class: 'hc-title' }, h('b', {}, info.title)), row('주소', t.hash), h('div', { class: 'hc-foot' }, '⌘W 닫기 · ⌘⇧[ ⌘⇧] 넘기기 · 끌어서 오른쪽·아래에 놓으면 나란히')]
    }
    if (kind === 'run') {
      const r = data.runs.find((x) => String(x.id) === id)
      if (!r) return null
      const label = { running: '도는 중', success: '성공', failed: '실패', stopped: '멈춤' }
      return [h('div', { class: 'hc-title' }, h('b', {}, `#${r.id} ${r.job_name || r.job_id}`)),
        row('상태', label[r.status] || r.status), row('시작', when(r.started_at)), row('끝', when(r.ended_at)),
        row('걸린 시간', r.ended_at && r.started_at ? `${Math.max(1, Math.round((r.ended_at - r.started_at) / 60))}분` : ''),
        row('비용', r.cost_usd ? `$${r.cost_usd.toFixed(2)}` : ''), row('폴더', r.folder ? HF.tilde(r.folder) : ''),
        r.error ? h('div', { class: 'hc-err' }, cut(r.error, 160)) : r.result ? h('div', { class: 'hc-body' }, cut(r.result.replace(/\s+/g, ' '), 200)) : null]
    }
    if (kind === 'usage') {
      const u = data.usage
      if (!u) return null
      const part = (name, a) => (a?.limits?.length ? [h('div', { class: 'hc-sub' }, `${name}${a.plan ? ` · ${a.plan}` : ''}`), ...a.limits.map((l) => row(l.label, `${Math.round(l.used)}% 씀${l.resets ? ` · ${l.resets} 초기화` : l.resets_at ? ` · ${when(l.resets_at)} 초기화` : ''}`))] : [])
      return [h('div', { class: 'hc-title' }, h('b', {}, '남은 사용량')), ...part('Claude Code', u.claude), ...part('Codex', u.codex), ...part('Antigravity', u.antigravity), h('div', { class: 'hc-foot' }, '현황 탭에서 자세히')]
    }
    if (kind === 'jobs') {
      const rs = data.runs.filter((r) => r.status === 'running')
      return rs.length ? [h('div', { class: 'hc-title' }, h('b', {}, `도는 Job ${rs.length}`)), ...rs.map((r) => row(`#${r.id}`, `${r.job_name || r.job_id} · ${ago(r.started_at)} 시작`))] : null
    }
    if (kind === 'subs') {
      const xs = data.sessions.filter((x) => x.live && x.helper_of?.auto)
      return xs.length ? [h('div', { class: 'hc-title' }, h('b', {}, `하위 세션 ${xs.length}`)), ...xs.map((x) => row(`${x.helper_of.level}단계`, `${x.helper_of.role} — ${cut(x.title || x.name || '', 40)}`))] : null
    }
    return null
  }
  function tipShow(el, e) {
    const key = el.dataset.hover
    let body = null
    if (key) body = hoverCard(key)
    const text = !body ? (el.getAttribute('title') || el.dataset.tip || '') : ''
    if (!body && !text) return
    if (text && el.hasAttribute('title')) { el.dataset.tip = text; el.removeAttribute('title') }
    tip?.remove()
    tip = h('div', { class: `wb-tip${body ? ' card' : ''}`, role: 'tooltip' }, body || text)
    document.body.append(tip)
    const r = el.getBoundingClientRect()
    const w = tip.offsetWidth, hh = tip.offsetHeight
    let x = body ? r.right + 8 : (e?.clientX ?? r.left) - w / 2, y = body ? r.top : r.bottom + 6
    if (body && x + w > window.innerWidth - 8) x = r.left - w - 8
    if (!body && y + hh > window.innerHeight - 8) y = r.top - hh - 6
    tip.style.left = `${Math.round(Math.max(8, Math.min(x, window.innerWidth - w - 8)))}px`
    tip.style.top = `${Math.round(Math.max(8, Math.min(y, window.innerHeight - hh - 8)))}px`
  }
  function tipHide() {
    clearTimeout(tipT)
    if (tipFor && tipFor.dataset.tip && !tipFor.hasAttribute('title')) tipFor.setAttribute('title', tipFor.dataset.tip)
    tipFor = null
    tip?.remove()
    tip = null
  }
  document.addEventListener('pointerover', (e) => {
    if (e.pointerType === 'touch') return
    const el = e.target.closest?.('[data-hover], [title]')
    if (el === tipFor) return
    tipHide()
    if (!el || el.closest('dialog.wb-pal') || el.tagName === 'svg' || el.closest('svg.erd, svg.sysd')) return
    tipFor = el
    // 짧은 말풍선은 바로, 자세히 카드는 조금 기다렸다가
    tipT = setTimeout(() => { if (tipFor === el && el.isConnected) tipShow(el, e) }, el.dataset.hover ? 450 : 350)
  }, true)
  document.addEventListener('pointerdown', tipHide, true)
  document.addEventListener('keydown', tipHide, true)
  document.addEventListener('scroll', tipHide, true)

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
    box.replaceChildren(...(runs.length ? runs.map((r) => h('a', { class: `wb-run s-${r.status}`, href: `#run-${r.id}`, 'data-hover': `run:${r.id}` },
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
    if (us) { us.textContent = parts.join(' · '); us.dataset.hover = 'usage' }
    const running = data.runs.filter((r) => r.status === 'running').length
    const jobs = $('wbs-jobs')
    if (jobs) { jobs.hidden = !running; jobs.textContent = `도는 Job ${running}`; jobs.dataset.hover = 'jobs' }
    const subs = data.sessions.filter((x) => x.live && x.helper_of?.auto).length
    const sb = $('wbs-subs')
    if (sb) { sb.hidden = !subs; sb.textContent = `하위 세션 ${subs}`; sb.dataset.hover = 'subs' }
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
      { label: '다음 탭', keys: '⌘⇧]  ⌃Tab', run: () => step(1) },
      { label: '이전 탭', keys: '⌘⇧[  ⌃⇧Tab', run: () => step(-1) },
      { label: '마지막 탭', keys: '⌘9', run: () => goTab(9) },
      { label: '탐색 보이기/숨기기', keys: '⌘B', run: toggleExplorer },
      { label: '아래 패널 접기/펴기', keys: '⌃`', run: panelToggle },
      { label: '아래 패널: 나를 기다리는 일', run: () => panelShow('wait') },
      { label: '아래 패널: 실행 기록', run: () => panelShow('runs') },
      { label: '아래 패널: 알림', run: () => panelShow('note') },
      { label: '테마 바꾸기 (어둡게 · 밝게 · 시스템)', run: nextTheme },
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
    if (e.metaKey && e.shiftKey && (e.code === 'BracketRight' || e.code === 'BracketLeft')) { e.preventDefault(); step(e.code === 'BracketRight' ? 1 : -1); return }
    if (e.metaKey && e.altKey && (e.key === 'ArrowRight' || e.key === 'ArrowLeft')) { e.preventDefault(); step(e.key === 'ArrowRight' ? 1 : -1); return }
    if (e.metaKey && !e.shiftKey && !e.altKey && /^Digit[1-9]$/.test(e.code)) { e.preventDefault(); goTab(Number(e.code.slice(5))); return }
    if (document.querySelector('dialog[open]')) return
    if (e.metaKey && !e.shiftKey && k === 'b' && !typing(e)) { e.preventDefault(); toggleExplorer(); return }
    if (e.metaKey && !e.shiftKey && k === 'w') { e.preventDefault(); if (active) closeTab(active); return }
    if (e.metaKey && !e.shiftKey && k === 'n' && !typing(e)) { e.preventDefault(); HFViews.sessions.newSession?.(); return }
    if (e.metaKey && e.key === ',') { e.preventDefault(); HF.go('#settings'); return }

  }, true)

  // ── 칸 크기 조절: 탐색 폭 · 옆 묶음 · 아래 패널. 끌기, 두 번 누르면 처음 크기, 화살표 키. 이 브라우저에 기억 ──
  const SZ = { exp: [268, 180, 560, 'px'], panel: [220, 110, 640, 'px'], side: [46, 18, 80, '%'] }
  function setSize(k, v, save = true) {
    const [d, lo, hi, unit] = SZ[k]
    v = Math.round(Math.max(lo, Math.min(hi, Number.isFinite(v) ? v : d)))
    document.documentElement.style.setProperty(`--wb-${k}`, `${v}${unit}`)
    if (save) store.set(`hfsz-${k}`, String(v))
    return v
  }
  for (const k of Object.keys(SZ)) setSize(k, Number(store.get(`hfsz-${k}`, '')) || SZ[k][0], false)
  const cur = (k) => Number(getComputedStyle(document.documentElement).getPropertyValue(`--wb-${k}`).replace(/[^\d.]/g, '')) || SZ[k][0]
  function sash(k, el, vertical, measure, label) {
    Object.assign(el, { tabIndex: 0, title: `${label} — 끌어서 크기 바꾸기, 두 번 누르면 처음 크기` })
    el.setAttribute('role', 'separator')
    el.setAttribute('aria-label', label)
    el.setAttribute('aria-orientation', vertical ? 'vertical' : 'horizontal')
    el.addEventListener('pointerdown', (e) => {
      if (e.button !== 0) return
      e.preventDefault()
      el.setPointerCapture(e.pointerId)
      document.body.classList.add('wb-resizing', vertical ? 'rx' : 'ry')
      const move = (ev) => setSize(k, measure(ev))
      const up = () => {
        el.removeEventListener('pointermove', move)
        el.removeEventListener('pointerup', up)
        el.removeEventListener('pointercancel', up)
        document.body.classList.remove('wb-resizing', 'rx', 'ry')
        window.dispatchEvent(new Event('resize'))
      }
      el.addEventListener('pointermove', move)
      el.addEventListener('pointerup', up)
      el.addEventListener('pointercancel', up)
    })
    el.addEventListener('dblclick', () => { setSize(k, SZ[k][0]); window.dispatchEvent(new Event('resize')) })
    el.addEventListener('keydown', (e) => {
      const step = SZ[k][3] === '%' ? 2 : 16
      const grow = { exp: ['ArrowRight', 'ArrowLeft'], panel: ['ArrowUp', 'ArrowDown'], side: document.querySelector('.wb-split.down') ? ['ArrowUp', 'ArrowDown'] : ['ArrowLeft', 'ArrowRight'] }[k]
      if (e.key === grow[0]) { e.preventDefault(); setSize(k, cur(k) + step) }
      else if (e.key === grow[1]) { e.preventDefault(); setSize(k, cur(k) - step) }
    })
    return el
  }
  {
    const exp = $('wb-exp'), split = document.querySelector('.wb-split'), panel = $('wb-panel'), g2 = $('wb-g2')
    if (exp) exp.after(sash('exp', h('div', { class: 'wb-sash v wb-sash-exp' }), true, (ev) => ev.clientX - exp.getBoundingClientRect().left, '탐색 폭'))
    if (split && g2) g2.before(sash('side', h('div', { class: 'wb-sash wb-sash-side', id: 'wb-sash-side', hidden: true }), true, (ev) => {
      const r = split.getBoundingClientRect()
      return split.classList.contains('down') ? (r.bottom - ev.clientY) / r.height * 100 : (r.right - ev.clientX) / r.width * 100
    }, '옆 묶음 크기'))
    if (panel) panel.prepend(sash('panel', h('div', { class: 'wb-sash h wb-sash-panel' }), false, (ev) => panel.getBoundingClientRect().bottom - ev.clientY, '아래 패널 높이'))
  }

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
    sideHas,
    side: { open: sideOpen, close: sideClose, has: (key) => side.docs.some((d) => d.key === key), view: openViewSide },
    palette: openPalette, panel: panelShow, theme: applyTheme,
    menu(id) {
      const run = { palette: openPalette, open: () => HFViews.find(), explorer: toggleExplorer, panel: panelToggle, theme: nextTheme, close: () => active && closeTab(active), newSession: () => HFViews.sessions.newSession?.(), settings: () => HF.go('#settings'), next: () => step(1), prev: () => step(-1) }[id]
      if (run) run()
      else if (/^tab[1-9]$/.test(id)) goTab(Number(id.slice(3)))
    },
  }
})()
