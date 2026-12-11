// hudson-fleet 화면: 워크플로우(DAG)와 Job 을 보여 주고, 실행하고, 승인하고, 진행 출력을 본다.
// 서버에서 온 값은 모두 글자로만 넣는다 (textContent). innerHTML 은 쓰지 않는다.
//
// 주소 뒤 # 로 보는 곳을 정한다: #live(현황) · #assign-<맡긴 일 번호> · #tasks(칸반) · #task-<작업 번호> · #sessions · #session-<세션 id> · #flows · #flow-<실행 번호> · #jobs · #run-<실행 번호> · #para · #para-<프로젝트 번호>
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
  // el 의 내용을 바꾼다. null·false 는 건너뛴다 (replaceChildren 은 null 을 "null" 글자로 넣는다)
  const fill = (el, ...kids) => el.replaceChildren(...kids.flat().filter((k) => k != null && k !== false))
  // SVG 요소 만들기
  const NS = 'http://www.w3.org/2000/svg'
  function s(tag, attrs = {}, ...kids) {
    const el = document.createElementNS(NS, tag)
    // on* 는 h 처럼 이벤트로 붙인다 (속성으로 적으면 함수가 글자로 들어가 동작하지 않는다)
    for (const [k, v] of Object.entries(attrs)) if (k.startsWith('on') && typeof v === 'function') el.addEventListener(k.slice(2), v); else el.setAttribute(k, v)
    el.append(...kids)
    return el
  }

  // 선 아이콘 (이모지·기호 글자 대신): 글자색을 따르고 글자 크기에 맞춘다
  const ICON = {
    hand: '<path d="M18 11V6a2 2 0 0 0-4 0v5"/><path d="M14 10V4a2 2 0 0 0-4 0v6"/><path d="M10 10.5V6a2 2 0 0 0-4 0v8"/><path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.9-6-2.4l-3.6-3.6a2 2 0 0 1 2.8-2.8L7 15"/>',
    play: '<path d="M7 4.5v15l12-7.5z"/>',
    check: '<path d="M4.5 12.5l5 5L19.5 7"/>',
    checkbox: '<rect x="3.5" y="3.5" width="17" height="17" rx="3"/><path d="M8 12.5l3 3 5-6"/>',
    pencil: '<path d="M4 20h4L19 9l-4-4L4 16z"/><path d="M13.5 6.5l4 4"/>',
    x: '<path d="M6 6l12 12M18 6L6 18"/>',
    expand: '<path d="M14 4h6v6M10 20H4v-6M20 4l-7 7M4 20l7-7"/>',
    shrink: '<path d="M10 4v6H4M14 20v-6h6M10 10L3 3M14 14l7 7"/>',
    external: '<path d="M8 16L18 6M9 6h9v9"/>',
    right: '<path d="M9 5l7 7-7 7"/>',
    down: '<path d="M5 9l7 7 7-7"/>',
  }
  function lineIcon(name, size = 13, cls = 'hfi') {
    const el = s('svg', { width: size, height: size, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', 'stroke-width': 2, 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': 'true', class: cls })
    el.innerHTML = ICON[name] || ''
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
  const fileName = (p) => p.split('/').pop()
  const bytes = (n) => (n < 1024 ? `${n}B` : n < 1048576 ? `${(n / 1024).toFixed(1)}KB` : `${(n / 1048576).toFixed(1)}MB`)
  // 받은 데이터가 지난번과 같으면 다시 그리지 않는다 (열어 둔 결과물 페이지가 깜빡이지 않게)
  const lastSig = {}
  function changed(key, data) {
    const sig = JSON.stringify(data)
    if (lastSig[key] === sig) return false
    lastSig[key] = sig
    return true
  }

  // 읽기(GET)는 20초 안에 답이 없으면 그만둔다 (한 요청이 멈추면 2초마다 새로 읽기가 다 멈추므로).
  // 사람이 누른 동작(POST)은 서버가 오래 걸릴 수 있어(세션 옮기기, Finder 고르기) 기본으로 끊지 않는다. timeout 으로 따로 줄 수 있다
  // 워크스페이스: 사이드바에서 고른 기기 (없으면 이 Mac, 이 창에 기억). 다른 기기면 화면이 읽는 /api/… 를
  // 이 앱 서버가 그 기기로 넘긴다 (/api/peer/<id>/…, 읽기만). 나를 기다리는 일·다른 컴퓨터·설정·터미널은 늘 이 Mac 것
  let device = null
  // 네이티브 앱이 다른 Mac 의 세션·프로젝트를 칸 안에 띄울 때는 주소의 dev= 로 (이 창만, 기억하지 않음)
  const devParam = new URLSearchParams(location.search).get('dev')
  if (devParam) device = devParam
  else try { device = localStorage.getItem('hfdevice') || null } catch { /* 이 창만 */ }
  const LOCAL_ONLY = /^\/api\/(waiting|remote|peer|status|settings|mcp|hook|fonts|terminal-apps|retention|pick-folder|update)\b/
  const viaDevice = (path) => !!device && path.startsWith('/api/') && !LOCAL_ONLY.test(path)
  const apiPath = (path) => (viaDevice(path) ? `/api/peer/${encodeURIComponent(device)}${path.slice(4)}` : path)

  // ── 알림 통로 (/api/stream): 자주 묻는 것(세션 목록·대화·바뀐 파일·Tasks…)은 서버가 지켜보다가 바뀌면 바로 보내 준다 ──
  // 한 번 물은 길을 구독해 두고 그다음부터는 받아 둔 답을 쓴다 (서버에 다시 묻지 않음). 바뀐 답이 오면 바로 다시 그린다.
  // 20초 동안 다시 묻지 않은 길(숨은 탭·닫은 화면)은 구독을 푼다. 통로가 끊기면 다시 이을 때까지 예전처럼 묻는다
  const LIVE_PATH = /^\/api\/(sessions|waiting|live|todo|assignments|presets|projects|board|session|session\/activity|session\/files|helpers)(\?[^#]*)?$/
  const live = { ws: null, open: false, got: new Map(), subs: new Set(), used: new Map(), retry: 0, next: 0, kick: null }
  const liveable = (path, local) => !local && path.length <= 400 && LIVE_PATH.test(path) && !/[?&]wait=/.test(path) && (!device || viaDevice(path))
  function liveConnect() {
    if (live.ws || typeof WebSocket === 'undefined' || Date.now() < live.next) return
    const url = `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}${device ? `/api/peer/${encodeURIComponent(device)}/stream` : '/api/stream'}`
    let ws
    try { ws = new WebSocket(url) } catch { return }
    live.ws = ws
    ws.onopen = () => { live.open = true; for (const p of live.used.keys()) { live.subs.add(p); ws.send(JSON.stringify({ sub: p })) } }
    ws.onmessage = (e) => {
      // {"p": 길, "b": 답} — 답은 맨 뒤라 잘라서 글 그대로 둔다 (쓸 때마다 새로 풀어, 화면끼리 같은 것을 고치지 않게)
      const s = typeof e.data === 'string' ? e.data : ''
      const i = s.indexOf(',"b":')
      if (!s.startsWith('{"p":') || i < 0) return
      let p
      try { p = JSON.parse(s.slice(5, i)) } catch { return }
      if (!live.subs.has(p)) return
      live.retry = 0
      live.got.set(p, s.slice(i + 5, -1))
      clearTimeout(live.kick)
      live.kick = setTimeout(() => { if (!window.hfPaused) tick() }, 30)
    }
    ws.onclose = () => {
      if (live.ws !== ws) return
      live.ws = null; live.open = false; live.got.clear(); live.subs.clear()
      live.next = Date.now() + Math.min(1000 * 2 ** live.retry++, 60000)
    }
  }
  function liveGet(path) {
    live.used.set(path, Date.now())
    if (!live.ws) liveConnect()
    if (!live.open) return undefined
    if (!live.subs.has(path)) { live.subs.add(path); live.ws.send(JSON.stringify({ sub: path })); return undefined }
    const t = live.got.get(path)
    if (t === undefined) return undefined
    try { return JSON.parse(t) } catch { return undefined }
  }
  setInterval(() => {
    const old = Date.now() - 20000
    for (const [p, at] of live.used) {
      if (at >= old) continue
      live.used.delete(p); live.got.delete(p)
      if (live.subs.delete(p) && live.open) live.ws.send(JSON.stringify({ unsub: p }))
    }
  }, 10000)

  async function api(path, body, { timeout = body ? 0 : 20000, local = false } = {}) {
    // 폴더 고르는 창은 이 Mac 화면에 떠 이 Mac 의 폴더를 고르므로, 다른 기기를 볼 때는 경로를 적게 한다
    if (!local && device && path === '/api/pick-folder') throw new Error('다른 Mac 을 볼 때는 폴더 고르는 창을 쓸 수 없어요. 그 Mac 의 폴더 경로를 적어 주세요')
    // 알림 통로로 받아 둔 답이 있으면 그것 (쓰기 뒤에는 비워 서버에서 새로)
    if (!body && liveable(path, local)) { const v = liveGet(path); if (v !== undefined) return v }
    if (body) live.got.clear()
    const opts = body ? { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) } : { cache: 'no-store' }
    const ctl = timeout ? new AbortController() : null
    const timer = ctl ? setTimeout(() => ctl.abort(), timeout) : null
    if (ctl) opts.signal = ctl.signal
    let r
    try { r = await fetch(local ? path : apiPath(path), opts) } catch (e) { throw new Error(ctl?.signal.aborted ? '서버 응답이 늦어요 (시간 초과)' : e.message) } finally { clearTimeout(timer) }
    const data = await r.json().catch(() => ({}))
    if (!r.ok) throw new Error(data.error || `요청 실패 (${r.status})`)
    return data
  }

  // 손이 닿은 목록: 누르는 중이거나 키보드 초점이 안에 있으면 다시 그리지 않는다
  // (2초마다 새로 그리면 누르던 버튼이 바뀌어 눌림이 사라지고, 키보드 초점이 빠진다)
  let pressed = null
  document.addEventListener('pointerdown', (e) => { pressed = e.target }, true)
  document.addEventListener('pointerup', () => setTimeout(() => { pressed = null }, 0), true)
  document.addEventListener('pointercancel', () => { pressed = null }, true)
  function handsOn(el) {
    if (!el) return false
    if (pressed && el.contains(pressed)) return true
    const a = document.activeElement
    return !!a && a !== document.body && el.contains(a) && a.matches(':focus-visible')
  }
  // 안에서 글을 고르는 중인가 (다시 그리면 고른 것이 풀린다)
  function selecting(el) {
    const sel = window.getSelection?.()
    return !!sel && !sel.isCollapsed && !!sel.anchorNode && el.contains(sel.anchorNode)
  }
  // 다시 그려도 쓰던 글과 펼친 칸이 남게: id 가 있는 입력칸의 값·초점·커서, data-k 가 있는 <details> 의 펼침
  function keep(box, render) {
    const vals = {}
    for (const el of box.querySelectorAll('textarea[id], input[id], select[id]')) {
      if (el.type === 'checkbox' || el.type === 'radio' || el.type === 'hidden') continue
      vals[el.id] = { v: el.value, f: document.activeElement === el, s: el.selectionStart, e: el.selectionEnd }
    }
    const open = {}
    for (const d of box.querySelectorAll('details[data-k]')) open[d.dataset.k] = d.open
    render()
    for (const [id, k] of Object.entries(vals)) {
      const el = document.getElementById(id)
      if (!el || !box.contains(el)) continue
      if (el.tagName === 'SELECT' && ![...el.options].some((o) => o.value === k.v)) continue
      el.value = k.v
      if (k.f) { el.focus(); try { if (k.s != null) el.setSelectionRange(k.s, k.e) } catch { /* 커서가 없는 칸 */ } }
    }
    for (const d of box.querySelectorAll('details[data-k]')) if (d.dataset.k in open) d.open = open[d.dataset.k]
  }

  function toast(msg) {
    const t = $('toast')
    t.textContent = msg
    t.hidden = false
    clearTimeout(toast.timer)
    toast.timer = setTimeout(() => (t.hidden = true), 5000)
  }

  // 확인·입력 창. Mac 앱의 웹뷰(wry)는 confirm·prompt 를 띄우지 못해 늘 취소로 끝나므로 화면 안에 직접 그린다.
  // 칸이 없으면 확인을 누를 때 true, 칸이 있으면 입력한 값들의 배열, 취소하면 null.
  // 글 칸에 suggest: [{value, label}] 를 주면 고를 수 있는 후보가 뜨고, pick: {label, run: async (지금 값) => 새 값} 을 주면 옆에 버튼이 생긴다.
  // 고르기 칸에 onchange: (값, f) => … 를 주면 바꿀 때 불린다. f.value(i) 로 다른 칸 값을, f.options(i, [{value, label}], 고른 값) 으로 다른 고르기 칸의 목록을 바꾼다
  function ask({ title, body = '', ok = '확인', danger = false, fields = [], wide = false, onopen = null }) {
    const dlg = $('ask')
    dlg.classList.toggle('wide', wide)
    $('ask-title').textContent = title
    $('ask-body').textContent = body
    $('ask-body').hidden = !body
    // 고르기 칸: group 이 있는 보기는 그 이름의 묶음(optgroup) 안에
    const optEls = (list, value) => {
      const one = (o) => h('option', { value: o.value, selected: o.value === value, disabled: !!o.disabled }, o.label)
      const groups = [...new Set(list.filter((o) => o.group).map((o) => o.group))]
      return [...list.filter((o) => !o.group).map(one), ...groups.map((g) => h('optgroup', { label: g }, list.filter((o) => o.group === g).map(one)))]
    }
    // checks: 여러 개 고르기(값은 고른 value 배열), check: 켜고 끄기 하나(값은 true/false)
    const checksEl = (f, i) => {
      const box = h('div', { id: `ask-f${i}`, class: 'ask-checks', role: 'group', 'aria-label': f.label },
        f.checks.length ? f.checks.map((o) => h('label', { class: 'ask-check' },
          h('input', { type: 'checkbox', value: o.value, checked: (f.value || []).includes(o.value) || null, disabled: o.disabled || null }),
          h('span', {}, h('b', {}, o.label), o.note ? h('small', { class: 'sub' }, o.note) : null))) : h('small', { class: 'sub' }, f.empty || '고를 것이 없어요'))
      Object.defineProperty(box, 'value', { get: () => [...box.querySelectorAll('input:checked')].map((x) => x.value) })
      return box
    }
    const checkEl = (f, i) => {
      const c = h('input', { type: 'checkbox', id: `ask-f${i}`, checked: f.value ? true : null })
      Object.defineProperty(c, 'value', { get: () => c.checked, set: (v) => { c.checked = !!v } })
      return c
    }
    const inputs = fields.map((f, i) => f.checks ? checksEl(f, i) : f.check ? checkEl(f, i) : f.options
      ? h('select', { id: `ask-f${i}`, 'aria-describedby': f.note ? `ask-n${i}` : null }, optEls(f.options, f.value))
      : f.multiline
        ? (() => { const t = h('textarea', { id: `ask-f${i}`, rows: f.rows || 3, placeholder: f.placeholder || '' }); t.value = f.value ?? ''; return t })()
        : h('input', { id: `ask-f${i}`, value: f.value ?? '', placeholder: f.placeholder || '', list: f.suggest?.length ? `ask-l${i}` : null, autocomplete: 'off' }))
    const extra = (f, i) => {
      const parts = []
      if (f.suggest?.length) parts.push(h('datalist', { id: `ask-l${i}` }, f.suggest.map((o) => h('option', { value: o.value }, o.label || ''))))
      if (!f.pick) return parts
      const btn = h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => {
        btn.disabled = true
        try { const v = await f.pick.run(inputs[i].value); if (v) inputs[i].value = v } finally { btn.disabled = false; inputs[i].focus() }
      } }, f.pick.label)
      return [h('div', { class: 'ask-row' }, inputs[i], btn), ...parts]
    }
    $('ask-fields').replaceChildren(...fields.map((f, i) => {
      const note = f.note ? h('small', { class: 'ask-note', id: `ask-n${i}` }, f.note) : null
      if (f.checks) return h('div', { class: 'ask-field' }, h('span', {}, f.label), inputs[i], note)
      if (f.check) return h('div', { class: 'ask-field' }, h('label', { class: 'ask-checkline', for: `ask-f${i}` }, inputs[i], h('span', {}, f.label)), note)
      const more = f.options || f.multiline ? [] : extra(f, i)
      return h('label', { class: 'ask-field', for: `ask-f${i}` }, h('span', {}, f.label), ...(more.length && f.pick ? more : [inputs[i], ...more]), note)
    }))
    // 한 칸을 바꾸면 다른 고르기 칸의 목록이 따라 바뀌게 (예: 에이전트 → 모델·effort)
    const helper = {
      value: (j) => inputs[j]?.value,
      set: (j, v) => { if (inputs[j]) inputs[j].value = v },
      el: (j) => inputs[j],
      // 칸 보이기·숨기기 (예: 에이전트에 맞는 권한 칸만), 칸 아래 설명 바꾸기
      show: (j, on) => { const l = inputs[j]?.closest('.ask-field'); if (l) l.hidden = !on },
      note: (j, text) => { const n = document.getElementById(`ask-n${j}`); if (n) { n.textContent = text || ''; n.hidden = !text } },
      options: (j, list, value = '') => {
        const sel = inputs[j]
        if (!sel || sel.tagName !== 'SELECT') return
        sel.replaceChildren(...optEls(list, value))
        sel.value = list.some((o) => o.value === value) ? value : list[0]?.value ?? ''
        sel.dispatchEvent(new Event('change'))
      },
    }
    fields.forEach((f, i) => { if (f.onchange && (f.options || f.check)) inputs[i].addEventListener('change', () => f.onchange(inputs[i].value, helper)) })
    if (onopen) onopen(helper)
    $('ask-ok').textContent = ok
    $('ask-ok').classList.toggle('danger', danger)
    return new Promise((resolve) => {
      const finish = (v) => {
        $('ask-form').onsubmit = $('ask-cancel').onclick = dlg.oncancel = null
        if (dlg.open) dlg.close()
        resolve(v)
      }
      $('ask-form').onsubmit = (e) => { e.preventDefault(); finish(fields.length ? inputs.map((x) => x.value) : true) }
      $('ask-cancel').onclick = () => finish(null)
      dlg.oncancel = (e) => { e.preventDefault(); finish(null) } // Esc
      dlg.showModal()
      ;(inputs[0]?.focus ? inputs[0] : $('ask-cancel')).focus()
    })
  }

  // ⌘+Enter (Ctrl+Enter): 떠 있는 창(모달)의 확인 버튼을 누른다. 글 칸 안에서도 된다 (여러 줄 칸은 Enter 가 줄바꿈이라)
  // 확인 버튼: data-primary → 폼의 제출 버튼(확인 창·새 세션) → 아래 줄의 꽉 찬 버튼(안내 창의 다음·완료, 목록 창의 닫기)
  function primaryOf(dlg) {
    const vis = (b) => !!b && !b.disabled && b.offsetParent !== null
    const mark = dlg.querySelector('[data-primary]')
    if (vis(mark)) return mark
    const submit = [...dlg.querySelectorAll('button[type=submit]')].find(vis)
    if (submit) return submit
    const foot = [...dlg.querySelectorAll('.rwizf, .ask-acts')].reverse().find((f) => f.offsetParent !== null)
    const list = foot ? [...foot.querySelectorAll('button.btn')].filter((b) => vis(b) && !b.matches('.ghost, .quiet')) : []
    return list[list.length - 1] || null
  }
  const isModal = (d) => { try { return d.matches(':modal') } catch { return true } }
  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' || !(e.metaKey || e.ctrlKey) || e.shiftKey || e.altKey || e.isComposing || e.keyCode === 229) return
    // 맨 위 창: 지금 초점이 있는 창 (창 위에 창이 뜨면 DOM 차례와 다르다), 없으면 마지막으로 열린 모달
    const focused = document.activeElement?.closest?.('dialog[open]')
    const dlg = focused && isModal(focused) ? focused : [...document.querySelectorAll('dialog[open]')].reverse().find(isModal)
    const btn = dlg && primaryOf(dlg)
    if (!btn) return
    e.preventDefault()
    e.stopPropagation()
    if (btn.type === 'submit' && btn.form) btn.form.requestSubmit(btn)
    else btn.click()
  }, true)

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

  // ── 결과물 보기 ──

  // 마크다운을 화면 요소로 (제목, 목록, 코드, 인용, 표, 굵게·기울임·코드·링크). 글자는 모두 textContent 로 넣는다.
  function md(text) {
    const inline = (s) => {
      const out = []
      const re = /(`[^`]+`|\*\*[^*]+\*\*|\*[^*\s][^*]*\*|\[[^\]]+\]\([^)\s]+\))/
      let rest = s
      while (rest) {
        const m = rest.match(re)
        if (!m) { out.push(rest); break }
        if (m.index) out.push(rest.slice(0, m.index))
        const t = m[0]
        if (t[0] === '`') out.push(h('code', {}, t.slice(1, -1)))
        else if (t.startsWith('**')) out.push(h('b', {}, t.slice(2, -2)))
        else if (t[0] === '*') out.push(h('i', {}, t.slice(1, -1)))
        else {
          const [, label, href] = t.match(/^\[([^\]]+)\]\(([^)\s]+)\)$/)
          out.push(/^https?:\/\//.test(href) ? h('a', { href, target: '_blank', rel: 'noopener' }, label) : label)
        }
        rest = rest.slice(m.index + t.length)
      }
      return out
    }
    const root = h('div', { class: 'md' })
    const lines = text.replace(/\r/g, '').split('\n')
    const isBlock = (l) => /^(#{1,4}\s|```|\s*[-*+]\s|\s*\d+[.)]\s|>|\|)/.test(l)
    let i = 0
    while (i < lines.length) {
      const l = lines[i]
      if (/^```/.test(l)) {
        const buf = []
        for (i++; i < lines.length && !/^```/.test(lines[i]); i++) buf.push(lines[i])
        i++
        root.append(h('pre', {}, buf.join('\n')))
      } else if (/^#{1,4}\s/.test(l)) {
        const [, marks, body] = l.match(/^(#{1,4})\s+(.*)/)
        root.append(h(`h${marks.length + 1}`, {}, inline(body)))
        i++
      } else if (/^\s*[-*+]\s/.test(l) || /^\s*\d+[.)]\s/.test(l)) {
        const ordered = /^\s*\d/.test(l)
        const list = h(ordered ? 'ol' : 'ul')
        for (; i < lines.length && (ordered ? /^\s*\d+[.)]\s/ : /^\s*[-*+]\s/).test(lines[i]); i++) {
          const text = lines[i].replace(/^\s*(?:[-*+]|\d+[.)])\s+/, '')
          const box = !ordered && text.match(/^\[( |x|X)\]\s*(.*)$/)
          // 체크리스트 "- [ ] 할 것" / "- [x] 한 것" (체크 칸은 읽기만. 고칠 수 있는 화면이 따로 켠다)
          list.append(box ? h('li', { class: 'task' }, h('input', { type: 'checkbox', class: 'chk', disabled: true, checked: box[1] !== ' ' }), ' ', inline(box[2])) : h('li', {}, inline(text)))
        }
        root.append(list)
      } else if (/^>/.test(l)) {
        const buf = []
        for (; i < lines.length && /^>/.test(lines[i]); i++) buf.push(lines[i].replace(/^>\s?/, ''))
        root.append(h('blockquote', {}, inline(buf.join(' '))))
      } else if (/^\|/.test(l) && /^\|?\s*:?-{2,}/.test(lines[i + 1] || '')) {
        const cells = (row) => row.replace(/^\||\|\s*$/g, '').split('|').map((c) => c.trim())
        const head = cells(l)
        const body = []
        for (i += 2; i < lines.length && /^\|/.test(lines[i]); i++) body.push(cells(lines[i]))
        root.append(h('div', { class: 'tbl' }, h('table', {}, h('thead', {}, h('tr', {}, head.map((c) => h('th', {}, inline(c))))),
          h('tbody', {}, body.map((r) => h('tr', {}, r.map((c) => h('td', {}, inline(c)))))))))
      } else if (!l.trim()) {
        i++
      } else {
        const buf = []
        for (; i < lines.length && lines[i].trim() && !isBlock(lines[i]); i++) buf.push(lines[i])
        root.append(h('p', {}, inline(buf.join(' '))))
      }
    }
    return root
  }

  // CSV 를 표로 (따옴표 안의 쉼표·줄바꿈 처리). 200줄까지.
  function csvTable(text) {
    const rows = []
    let row = [], cell = '', quoted = false
    for (let i = 0; i < text.length; i++) {
      const c = text[i]
      if (quoted) {
        if (c === '"' && text[i + 1] === '"') { cell += '"'; i++ }
        else if (c === '"') quoted = false
        else cell += c
      } else if (c === '"') quoted = true
      else if (c === ',') { row.push(cell); cell = '' }
      else if (c === '\n') { row.push(cell); rows.push(row); row = []; cell = '' }
      else if (c !== '\r') cell += c
    }
    if (cell || row.length) { row.push(cell); rows.push(row) }
    const [head = [], ...body] = rows
    return h('div', { class: 'tbl' },
      h('table', {}, h('thead', {}, h('tr', {}, head.map((c) => h('th', {}, c)))), h('tbody', {}, body.slice(0, 200).map((r) => h('tr', {}, r.map((c) => h('td', {}, c)))))),
      body.length > 200 ? h('p', { class: 'sub' }, `${body.length}줄 중 200줄만 보여요`) : null)
  }

  // 파일 미리 보기 (결과물·세션이 만든 파일 같이 쓴다): HTML 은 떼어 띄우고, 마크다운·CSV·글자는 읽어서 그린다
  function preview(kind, raw0, title) {
    const raw = apiPath(raw0)
    const body = h('div', { class: 'art-body' })
    if (kind === 'html') body.append(h('iframe', { src: raw, sandbox: 'allow-scripts', title }))
    else if (kind === 'image') body.append(h('img', { src: raw, alt: title }))
    else if (kind === 'video') body.append(h('video', { src: raw, controls: true, preload: 'metadata', title }))
    else if (kind === 'audio') body.append(h('audio', { src: raw, controls: true, preload: 'metadata', title }))
    else if (kind === 'file') body.append(h('p', { class: 'sub art-none' }, '여기서 미리 볼 수 없는 파일이에요. 기본 앱으로 열어 보세요.'))
    else {
      body.append(h('p', { class: 'sub art-none' }, '불러오는 중…'))
      fetch(raw, { cache: 'no-store' }).then(async (r) => {
        if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || '읽지 못했어요.')
        return r.text()
      }).then((t) => {
        body.replaceChildren(kind === 'markdown' ? md(t) : kind === 'csv' ? csvTable(t) : h('pre', {}, t.length > 200000 ? `${t.slice(0, 200000)}\n…` : t))
      }).catch((e) => body.replaceChildren(h('p', { class: 'sub art-none' }, e.message || '읽지 못했어요.')))
    }
    return body
  }

  async function openArtifact(id, how) {
    try { await api(`/api/artifacts/${id}/open`, { how }) } catch (e) { toast(e.message) }
  }

  // 결과물 칸: 파일마다 탭, 버전 고르기, 미리 보기. key 는 화면의 자리 (지금 보는 파일과 버전을 기억한다)
  const artView = new Map()
  function artifactsBlock(key, list) {
    if (!list?.length) return null
    const cur = artView.get(key)
    const base = list.find((a) => a.id === cur?.base) || list[0]
    const viewId = cur?.base === base.id ? cur.id : base.id
    const pick = (a, id) => {
      artView.set(key, { base: a.id, id })
      box.replaceWith(artifactsBlock(key, list))
    }
    const versions = base.versions || []
    const tabs = list.length > 1
      ? h('div', { class: 'art-tabs', role: 'tablist' }, list.map((a) =>
          h('button', { type: 'button', role: 'tab', class: `art-tab${a.id === base.id ? ' on' : ''}`, 'aria-selected': a.id === base.id ? 'true' : 'false', onclick: () => pick(a, a.id) }, fileName(a.path))))
      : null
    const select = versions.length > 1
      ? h('select', { 'aria-label': '버전', onchange: (e) => pick(base, Number(e.target.value)) },
          versions.map((v, i) => h('option', { value: v.id, selected: v.id === viewId }, `버전 ${versions.length - i} · ${when(v.created_at)}${v.run_id === base.run_id ? ' (이 실행)' : ''}`)))
      : null
    const body = preview(base.kind, `/api/artifacts/${viewId}/raw`, base.path)
    const box = h('div', { class: 'art' },
      tabs,
      h('div', { class: 'art-head' },
        h('code', {}, base.path),
        h('span', { class: 'sub' }, bytes(base.size)),
        select,
        h('span', { class: 'art-actions' },
          h('button', { class: 'btn ghost sm', type: 'button', onclick: () => openArtifact(viewId, 'app') }, '기본 앱으로 열기'),
          h('button', { class: 'btn ghost sm', type: 'button', onclick: () => openArtifact(viewId, 'finder') }, 'Finder 에서 보기'))),
      body)
    return box
  }

  // ── 보는 곳 ──

  const sel = { view: 'live', flowRun: null, step: null, run: null, paraProject: null, assign: null, task: null, session: null, edit: null, flowInfo: null, jobInfo: null, infoStep: null }
  let shownFlow = null // 지금 보이는 워크플로우 실행 (도는 중이면 계속 새로 읽는다)
  let shownStep = null // 지금 보이는 단계의 Job 실행
  let shownRun = null // Job 화면에서 보이는 실행

  function route() {
    const hash = location.hash
    let m
    sel.edit = null
    const was = [sel.flowInfo, sel.jobInfo]
    sel.flowInfo = null
    sel.jobInfo = null
    if ((m = hash.match(/^#wf-(.+)$/))) Object.assign(sel, { view: 'flows', flowRun: null, flowInfo: decodeURIComponent(m[1]) })
    else if ((m = hash.match(/^#job-(.+)$/))) Object.assign(sel, { view: 'jobs', run: null, jobInfo: decodeURIComponent(m[1]) })
    else if ((m = hash.match(/^#flowedit(?:-(.+))?$/))) Object.assign(sel, { view: 'flows', flowRun: null, edit: m[1] ? decodeURIComponent(m[1]) : '' })
    else if ((m = hash.match(/^#flow-(\d+)$/))) Object.assign(sel, { view: 'flows', flowRun: Number(m[1]) })
    else if ((m = hash.match(/^#run-(\d+)$/))) Object.assign(sel, { view: 'jobs', run: Number(m[1]) })
    else if (hash === '#jobs') Object.assign(sel, { view: 'jobs', run: null })
    // 네이티브 앱의 Workflows 에서 [+ 새 Job]·[고치기] (#jobedit · #jobedit-<id>): Job 화면에서 편집 창을 연다
    else if ((m = hash.match(/^#jobedit(?:-(.+))?$/))) Object.assign(sel, { view: 'jobs', run: null, jobEdit: m[1] ? decodeURIComponent(m[1]) : '' })
    else if (hash === '#flows') Object.assign(sel, { view: 'flows', flowRun: null })
    else if ((m = hash.match(/^#para(?:-(\d+))?$/))) Object.assign(sel, { view: 'para', paraProject: m[1] ? Number(m[1]) : null })
    else if (hash === '#settings' || hash === '#settings-remote') Object.assign(sel, { view: 'settings' })
    else if (hash === '#extensions') Object.assign(sel, { view: 'extensions' })
    else if (hash === '#github') Object.assign(sel, { view: 'github' })
    else if ((m = hash.match(/^#presets(?:-(new|sub|edit|run)(?:-(.+))?)?$/))) Object.assign(sel, { view: 'presets', presetAct: m[1] || null, presetId: m[2] ? decodeURIComponent(m[2]) : null })
    else if ((m = hash.match(/^#tasks?(?:-(\d+))?$/))) Object.assign(sel, { view: 'tasks', task: m[1] ? Number(m[1]) : null })
    else if ((m = hash.match(/^#sessions?(?:-([0-9a-f-]{36}))?$/))) Object.assign(sel, { view: 'sessions', session: m[1] || null })
    else if ((m = hash.match(/^#assign-(\d+)$/))) Object.assign(sel, { view: 'live', assign: Number(m[1]) })
    else Object.assign(sel, { view: 'live', assign: null })
    if (sel.jobEdit != null) {
      const id = sel.jobEdit || null
      sel.jobEdit = null
      // 한 번만 연다 (화면을 다시 그려도 창이 겹치지 않게)
      if (!window.hfJobEditing) {
        window.hfJobEditing = true
        setTimeout(async () => {
          try { await window.HFEdit?.editJob(id) } finally {
            window.hfJobEditing = false
            // 네이티브 앱의 편집 탭이면: Job 목록(네이티브)으로 돌아가고 이 탭은 닫는다
            const native = window.webkit?.messageHandlers?.hf
            if (native && document.documentElement.classList.contains('embed')) { native.postMessage({ open: '#jobs' }); native.postMessage({ close: 1 }) } else go('#jobs')
          }
        }, 300)
      }
    }
    // 네이티브 앱 설정에서 연 [다른 컴퓨터] (#settings-remote): 그 카드만 보인다
    document.documentElement.classList.toggle('only-remote', hash === '#settings-remote')
    if (sel.view === 'flows' && sel.flowRun !== shownFlow?.id) {
      shownFlow = null; sel.step = null; shownStep = null
      // 지난 실행의 승인 버튼이 새로 고른 실행에 눌리지 않게 바로 감춘다 (새 실행을 읽으면 다시 보인다)
      $('flow-detail').hidden = true; $('step-detail').hidden = true
      changed('flow', null); changed('step', null)
    }
    if (sel.view === 'jobs' && sel.run !== shownRun?.id) { shownRun = null; $('detail').hidden = true; changed('run', null) }
    // 세션 화면: 지금 도는 차례가 늦어도 입력창이 바로 새 세션 것으로 바뀌게 (지난 세션에 보내지 않게)
    if (sel.view === 'sessions') window.HFViews?.sessions.select?.(sel.session)
    // 작업대 옆 묶음에 옮겨 둔 화면은 그쪽이 보이고 숨긴다 (HFWB.sideHas)
    for (const v of ['live', 'tasks', 'sessions', 'flows', 'jobs', 'para', 'settings', 'presets', 'extensions', 'github']) { if (sel.view !== v && window.HFWB?.sideHas?.(v)) continue; $(`view-${v}`).hidden = sel.view !== v }
    if (sel.view === 'presets') window.HFViews?.presets?.show(sel.presetAct, sel.presetId)
    // 워크플로우 그래프 편집기: 열려 있으면 목록·실행 칸을 숨긴다
    const editing = sel.view === 'flows' && sel.edit !== null
    // 상세 보기: 열려 있으면 목록을 숨기고, 다른 것을 열면 지난 것을 바로 감춘다
    if (was[0] !== sel.flowInfo) { sel.infoStep = null; changed('flowinfo', null); $('flow-info').hidden = true }
    if (was[1] !== sel.jobInfo) { changed('jobinfo', null); $('job-info').hidden = true }
    if (!sel.flowInfo) $('flow-info').hidden = true
    if (!sel.jobInfo) $('job-info').hidden = true
    $('job-lists').hidden = !!sel.jobInfo
    $('flow-lists').hidden = editing || !!sel.flowInfo
    if (editing) { $('flow-detail').hidden = true; $('step-detail').hidden = true; window.HFEdit?.openFlow(sel.edit || null) } else window.HFEdit?.close()
    // 지금 화면 (세션 화면의 크게 보기처럼 화면마다 틀을 바꾸는 스타일이 쓴다)
    document.body.dataset.view = sel.view
    for (const a of document.querySelectorAll('.menu .item[data-view]')) {
      // Job 은 Workflows 안의 칸이라 Workflows 를 켠다
      const on = a.dataset.view === (sel.view === 'jobs' ? 'flows' : sel.view)
      a.classList.toggle('on', on)
      if (on) a.setAttribute('aria-current', 'page')
      else a.removeAttribute('aria-current')
    }
    if (!sel.flowRun) { $('flow-detail').hidden = true; $('step-detail').hidden = true }
    if (!sel.run) $('detail').hidden = true
    tick()
  }
  window.addEventListener('hashchange', route)

  // 세션 창(새 창, 주소에 ?solo): 메뉴·목록·도구 줄 없이 그 세션만
  document.body.classList.toggle('solo', new URLSearchParams(location.search).has('solo'))

  // 앱 메뉴 숨기기: 메뉴 위 hudson-fleet 옆 아이콘으로 숨기고, 왼쪽 위 hudson-fleet 표시로 다시 보인다 (이 브라우저에 기억)
  function setSide(hide, moveFocus) {
    document.body.classList.toggle('noside', hide)
    $('side-close').setAttribute('aria-expanded', String(!hide))
    $('side-open').setAttribute('aria-expanded', String(!hide))
    try { localStorage.setItem('noside', hide ? '1' : '0') } catch { /* 기억 못 해도 됨 */ }
    if (moveFocus) (hide ? $('side-open') : $('side-close')).focus()
  }
  // 작업대: 아이콘 줄의 단추 하나로 탐색을 숨기고 보인다 (옛 사이드바는 숨기기만)
  $('side-close').onclick = () => setSide(!document.body.classList.contains('noside'), false)
  $('side-open').onclick = () => setSide(false, true)
  setSide((() => { try { return localStorage.getItem('noside') === '1' } catch { return false } })(), false)
  const go = (hash) => (location.hash === hash ? route() : (location.hash = hash))

  // ── 서버 상태와 나를 기다리는 일 ──

  async function refreshStatus() {
    try {
      const st = await api('/api/status')
      $('state').textContent = '이 Mac 서버 켜짐'
      $('dot').classList.add('on')
      $('version').textContent = `v${st.version}`
      HF.home = st.home || HF.home
    } catch {
      $('state').textContent = '서버 꺼짐'
      $('dot').classList.remove('on')
    }
  }


  // ── 바로 답하기: 앱 터미널에 뜬 메뉴(허락·보기 질문)를 카드로 보이고, 고르면 서버가 터미널에서 그 보기를 고른다 ──
  const OPT_KO = [
    [/^Yes, proceed\b/i, '예'],
    [/^Yes$/i, '예'],
    [/^Yes, and don[’']t ask again for:?\s*(.*)$/i, (m) => `예, 다음부터 묻지 않기${m[1] ? ` (${m[1]})` : ''}`],
    [/^Yes, and don[’']t ask again this session/i, '예, 이 세션 동안 묻지 않기'],
    [/^Yes, and switch to auto mode/i, '예, 그리고 자동 모드로 바꾸기'],
    [/^Yes, and switch to accept edits|^Yes, allow all edits/i, '예, 이 세션 동안 파일 고치기는 묻지 않기'],
    [/^Yes, I trust this folder/i, '예, 이 폴더를 믿어요'],
    [/^No, and tell \w+ what to do differently/i, '아니요, 다르게 해 줘…'],
    [/^No, exit$/i, '아니요, 끝내기'],
    [/^No$/i, '아니요'],
    [/^Type something/i, '직접 적기…'],
    [/^Chat about this/i, '이 질문은 대화로 답하기'],
    [/^Trust and continue/i, '믿고 계속'],
    [/^Submit answers/i, '이대로 제출하기'],
    [/^Cancel$/i, '취소'],
    [/^Back$/i, '뒤로'],
  ]
  function optKo(label) {
    const l = label.replace(/\s*\((?:y|a|n|esc|shift\+tab)\)\s*$/i, '')
    for (const [re, ko] of OPT_KO) {
      const m = l.match(re)
      if (m) return typeof ko === 'function' ? ko(m) : ko
    }
    return l
  }
  const HEAD_KO = { 'bash command': '명령을 실행해도 될까요?', command: '명령을 실행해도 될까요?', 'create file': '파일을 만들어도 될까요?', 'edit file': '파일을 고쳐도 될까요?', 'read file': '파일을 읽어도 될까요?', fetch: '웹 페이지를 열어도 될까요?', 'web fetch': '웹 페이지를 열어도 될까요?', 'web search': '웹을 찾아봐도 될까요?' }
  function menuTitle(m, agent) {
    const who = agent === 'codex' ? 'Codex' : agent === 'agy' ? 'Antigravity' : 'Claude'
    if (m.kind === 'question') return /^review your answers/i.test(m.question) ? '고른 답을 확인해 주세요' : `${who} 가 묻고 있어요`
    if (m.kind === 'trust') return '이 폴더를 믿을지 묻고 있어요'
    if (m.kind === 'permission') return HEAD_KO[(m.head || '').toLowerCase()] || (/run the following command|run this command/i.test(m.question) ? '명령을 실행해도 될까요?' : `${who} 가 허락을 기다려요`)
    return `${who} 가 고르기를 기다려요`
  }
  // x: {sid, title, agent, menu}. onDone(결과): 보낸 뒤 (다시 그리기)
  function menuCard(x, { onDone, head = true, local = false } = {}) {
    const m = x.menu
    const agentName = x.agent === 'codex' ? 'GPT' : x.agent === 'agy' ? 'Gemini' : 'Claude'
    const status = h('p', { class: 'mstatus', role: 'status' })
    const box = h('div', { class: `mcard k-${m.kind}`, tabindex: '0', 'aria-label': `${menuTitle(m, x.agent)}: ${x.title || ''}` })
    let busy = false
    const send = async (o, text) => {
      if (busy) return
      busy = true
      box.classList.add('busy')
      status.textContent = '보내는 중…'
      try {
        const r = await api('/api/session/answer', { sid: x.sid, sig: m.sig, pick: o.n, text: text || null }, { local })
        status.textContent = r.next ? '보냈어요. 다음 질문이 떴어요' : '보냈어요'
        // 키보드로 답했으면 새로 그린 카드로 초점을 옮긴다 (다음 질문도 숫자 키로)
        const hadFocus = box.contains(document.activeElement)
        if (hadFocus) document.activeElement.blur()
        onDone?.(r, hadFocus)
      } catch (e) {
        status.textContent = e.message
        busy = false
        box.classList.remove('busy')
        onDone?.(null)
      }
    }
    // 글을 적는 칸 (직접 적기, 다르게 시키기)
    const textRow = (o, label, placeholder) => {
      const input = h('input', { type: 'text', class: 'minput', placeholder, 'aria-label': placeholder })
      const go = () => { const v = input.value.trim(); if (o.kind === 'type' && !v) { input.focus(); return } send(o, v) }
      input.addEventListener('keydown', (e) => { if (e.isComposing || e.keyCode === 229) return; if (e.key === 'Enter') { e.preventDefault(); go() } else if (e.key === 'Escape') { e.preventDefault(); row.hidden = true } })
      const row = h('div', { class: 'mtext', hidden: true }, input, h('button', { class: 'btn sm', type: 'button', onclick: go }, label))
      row.open = () => { row.hidden = false; input.focus() }
      return row
    }
    const rows = []
    const opts = m.options.map((o) => {
      let tr = null
      if (o.kind === 'type') {
        tr = textRow(o, '보내기', '적어서 답하기')
        rows.push(tr)
      }
      return h('button', { class: `mopt o-${o.kind}${o.n - 1 === m.selected ? ' cur' : ''}`, type: 'button', title: o.label, onclick: () => (tr ? tr.open() : send(o)) },
        h('span', { class: 'mkey', 'aria-hidden': 'true' }, String(o.n)),
        h('span', { class: 'moptl' }, optKo(o.label), o.desc ? h('small', {}, o.desc) : null))
    })
    // 허락을 거절하며 다르게 시킬 말
    const no = m.kind === 'permission' ? m.options.find((o) => o.kind === 'no') : null
    let other = null
    if (no) {
      const tr = textRow(no, '거절하고 보내기', 'Claude 에게 다르게 시킬 말')
      rows.push(tr)
      other = h('button', { class: 'mlink', type: 'button', onclick: () => tr.open() }, '거절하고 다르게 시키기…')
    }
    const tabs = (m.tabs || []).filter((t) => t !== 'Submit')
    const review = /^review your answers/i.test(m.question || '')
    const detail = (m.detail || []).filter((d) => !/requires approval$/i.test(d)).slice(0, review ? 12 : 3)
    box.addEventListener('keydown', (e) => {
      if (e.target.closest('input') || e.metaKey || e.ctrlKey || e.altKey) return
      const k = Number(e.key)
      const o = m.options.find((x2) => x2.n === k)
      if (o) { e.preventDefault(); o.kind === 'type' ? rows.find(Boolean)?.open() : send(o) }
    })
    // Element.append 는 null 을 "null" 글자로 넣으니 걸러서 붙인다
    box.append(...[
      head ? h('div', { class: 'mhead' }, h('span', { class: 'wdot', 'aria-hidden': 'true' }),
        h('span', {}, h('b', {}, menuTitle(m, x.agent)), h('span', { class: 'wsub' }, `${cut(x.title || x.sid.slice(0, 8), 34)} · ${agentName}`))) : null,
      tabs.length > 1 ? h('p', { class: 'mtabs' }, `질문 ${tabs.length}개 · ${tabs.join(' · ')}`) : null,
      m.question && m.kind !== 'permission' && !review ? h('p', { class: 'mq' }, m.question) : null,
      m.kind === 'permission' && m.code?.length ? h('pre', { class: 'mcode' }, m.code.slice(0, 6).join('\n') + (m.code.length > 6 ? '\n…' : '')) : null,
      ...detail.map((d) => h('p', { class: 'mdesc' }, cut(d, 120))),
      h('div', { class: 'mopts' }, ...opts),
      ...rows,
      other,
      status,
      h('div', { class: 'mfoot' }, h('span', {}, '숫자 키로도 골라요'), h('a', { href: `#session-${x.sid}` }, '터미널에서 보기 →')),
    ].flat().filter((k) => k != null && k !== false))
    return box
  }

  // 답 창: 나를 기다리는 일의 줄을 누르면 사이드바 오른쪽(본문 위)에 뜬다. 숫자로 고르고 Esc·바깥 누르기로 닫는다
  let pop = null
  function closeAnswer() {
    if (!pop) return
    try { pop.dlg.close() } catch { /* 이미 */ }
    pop.dlg.remove()
    document.removeEventListener('mousedown', pop.outside, true)
    pop = null
  }
  function placeAnswer() {
    if (!pop) return
    // 작업대: 아래 패널의 그 줄 바로 위에 (줄의 왼쪽에 맞춰), 옛 사이드바면 사이드바 오른쪽에
    const row = document.querySelector(`#waiting [data-ask="${CSS.escape(pop.sid)}"]`)
    const r = row?.getBoundingClientRect()
    const h = pop.dlg.offsetHeight || 360
    const w = pop.dlg.offsetWidth || 440
    const side = document.querySelector('.side')
    const left = r ? Math.min(r.left, window.innerWidth - w - 12) : side && getComputedStyle(side).display !== 'none' ? side.getBoundingClientRect().right + 12 : 16
    const top = r ? r.top - h - 8 : 80
    pop.dlg.style.left = `${Math.round(Math.max(12, left))}px`
    pop.dlg.style.top = `${Math.round(Math.max(12, Math.min(top, window.innerHeight - h - 12)))}px`
  }
  function openAnswer(x) {
    if (pop?.sid === x.sid) { pop.dlg.querySelector('.mcard')?.focus(); return }
    closeAnswer()
    const dlg = h('dialog', { class: 'mpop', 'aria-label': `${menuTitle(x.menu, x.agent)}: ${x.title || ''}` })
    document.body.append(dlg)
    const outside = (e) => { if (pop && !dlg.contains(e.target) && !e.target.closest?.('[data-ask]')) closeAnswer() }
    pop = { sid: x.sid, sig: null, dlg, outside }
    dlg.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !e.isComposing) { e.preventDefault(); closeAnswer() } })
    // [터미널에서 보기]: 답 창을 닫고 그 세션으로 (다른 기기를 보는 중이면 이 Mac 으로 돌아가서)
    dlg.addEventListener('click', (e) => {
      const a = e.target.closest?.('a[href^="#session-"]')
      if (!a) return
      closeAnswer()
      if (device) { e.preventDefault(); switchDevice(null, a.getAttribute('href')) }
    })
    document.addEventListener('mousedown', outside, true)
    fillAnswer(x)
    // 대화창처럼 열지 않는다 (뒤 화면도 누를 수 있게). [open] 이라 네이티브 터미널은 열린 동안 숨는다
    dlg.show()
    placeAnswer()
    dlg.querySelector('.mcard')?.focus()
  }
  function fillAnswer(x) {
    if (!pop) return
    pop.sig = x.menu.sig
    pop.answered = false
    pop.expect = 0
    const card = menuCard(x, {
      local: true,
      onDone: (r) => {
        changed('waiting', null)
        // 보냈으면 다음 질문으로 다시 그려도 된다 (보내는 중 표시가 남아도). 다음 질문이 뜨는 사이 메뉴가 잠깐 안 보여도 창을 닫지 않는다
        if (pop && r) { pop.answered = true; if (r.next) pop.expect = Date.now() }
        // 다음 질문이 떴으면 이 창에서 이어서, 아니면 닫는다
        setTimeout(async () => { await refreshWaiting(true); if (pop && !r?.next) closeAnswer() }, 150)
      },
    })
    // 숫자 키로 답해 다음 질문이 뜨면 새 카드로 초점을 옮긴다 (옛 카드가 빠지며 초점이 사라져 다음 숫자 키가 안 먹지 않게)
    const had = pop.dlg.contains(document.activeElement) || document.activeElement === document.body
    pop.dlg.replaceChildren(card, h('p', { class: 'mpopfoot' }, `${x.menu.options.map((o) => o.n).slice(0, 3).join('·')} 고르기 · Esc 닫기`))
    placeAnswer()
    if (had) card.focus()
  }
  window.addEventListener('resize', () => placeAnswer())

  // force: 방금 답한 뒤처럼 카드에 초점이 있어도 새로 그린다
  async function refreshWaiting(force = false) {
    let data
    try { data = await api('/api/waiting') } catch { return }
    const list = data.waiting
    const reviews = data.reviews || []
    const failures = data.failures || []
    // 세션: 허락·답을 기다리면 늘, 일을 마쳤으면 그 뒤로 이 앱에서 아직 안 봤을 때만 (12시간 안)
    let seen = {}
    try { seen = JSON.parse(localStorage.getItem('hfseen') || '{}') } catch { /* 처음 */ }
    const now = Date.now() / 1000
    const sessions = (data.sessions || []).filter((x) => x.group === 'wait' || (x.group === 'idle' && !x.helper && x.since && now - x.since < 12 * 3600 && x.since > (seen[x.sid] || 0)))
    sessions.sort((a, b) => (a.group === 'wait' ? 0 : 1) - (b.group === 'wait' ? 0 : 1) || (b.since || 0) - (a.since || 0))
    const n = list.length + reviews.length + failures.length + sessions.length
    const badge = $('waiting-count')
    badge.hidden = n === 0
    badge.textContent = String(n)
    if (pop) {
      const cur = sessions.find((y) => y.sid === pop.sid && y.menu)
      if (!cur) { if (!(pop.expect && Date.now() - pop.expect < 6000)) closeAnswer() }
      else if (cur.menu.sig !== pop.sig && (pop.answered || !pop.dlg.querySelector('.mcard.busy')) && !pop.dlg.contains(document.activeElement?.closest?.('input'))) fillAnswer(cur)
    }
    const wbox = $('waiting')
    if (!force && handsOn(wbox)) return
    if (!changed('waiting', [sessions.map((x) => [x.sid, x.group, x.title, x.menu?.sig, x.menu?.selected, x.app, pop?.sid === x.sid]), reviews.map((a) => [a.id, a.text, a.questions]), failures.map((f) => [f.id, f.status, f.trigger_label, f.flow_name]), list.map((w) => [w.flow_run_id, w.flow_name, w.message])])) return
    wbox.replaceChildren(...(n
      ? [
          ...sessions.map((x, i) => {
            if (x.menu) {
              // 짧은 줄만 두고, 누르면 사이드바 오른쪽에 답 창을 띄운다
              const on = pop?.sid === x.sid
              return h('div', { class: `wait wask${on ? ' on' : ''}`, 'data-ask': x.sid, role: 'button', tabindex: '0', 'aria-label': `${menuTitle(x.menu, x.agent)}: ${x.title || ''} 에 답하기`,
                onclick: () => openAnswer(x), onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); openAnswer(x) } } },
                h('span', { class: 'wdot', 'aria-hidden': 'true' }),
                h('span', { class: 'wgrow' }, h('b', {}, menuTitle(x.menu, x.agent)), h('span', { class: 'wsub' }, `${cut(x.title || x.sid.slice(0, 8), 30)} · ${x.agent === 'codex' ? 'GPT' : x.agent === 'agy' ? 'Gemini' : 'Claude'}`)),
                h('span', { class: 'mtoggle' }, on ? '답하는 중' : '답하기'))
            }
            return h('a', { class: `wait${x.group === 'idle' ? ' calm' : ''}`, href: `#session-${x.sid}` },
              h('span', { class: 'wdot', 'aria-hidden': 'true' }),
              h('span', {}, h('b', {}, x.group === 'wait' ? '세션이 답을 기다려요' : '세션이 일을 마쳤어요'), h('span', { class: 'wsub' }, cut(x.title || x.sid.slice(0, 8), 40)),
                x.group === 'wait' && x.app ? h('span', { class: 'wsub wout' }, lineIcon('external', 11), ` ${x.app} · 앱 밖 터미널이라 그 창에서 답해요`) : null))
          }),
          ...reviews.map((a) => h('a', { class: 'wait', href: `#assign-${a.id}` },
            h('span', { class: 'wdot', 'aria-hidden': 'true' }),
            h('span', {}, h('b', {}, (() => { try { return JSON.parse(a.questions || '[]').length } catch { return 0 } })() ? '맡긴 일이 답을 기다려요' : '맡긴 일 확인'), h('span', { class: 'wsub' }, cut(a.text, 40))))),
          ...failures.map((f) => h('a', { class: 'wait', href: `#flow-${f.id}` },
            h('span', { class: 'wdot', 'aria-hidden': 'true' }),
            h('span', {}, h('b', {}, `${f.trigger_label === '예약' ? '예약' : '연계'} 실행 ${f.status === 'stopped' ? '멈춤' : '실패'}`), h('span', { class: 'wsub' }, cut(f.flow_name, 40))))),
          ...list.map((w) => h('a', { class: 'wait', href: `#flow-${w.flow_run_id}` },
            h('span', { class: 'wdot', 'aria-hidden': 'true' }),
            h('span', {}, h('b', {}, w.flow_name), h('span', { class: 'wsub' }, cut(w.message || '승인', 40))))),
        ]
      : [h('p', { class: 'wnone' }, '없어요')]))
  }

  // ── 워크플로우 ──


  // ── 예약·연계 ──
  const WHEN = { success: '성공하면', failure: '실패하면', always: '끝나면' }
  // 앞날 시각: 오늘·내일·M월 D일 HH:MM
  function whenNext(sec) {
    if (!sec) return '-'
    const d = new Date(sec * 1000)
    const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`
    const today = new Date()
    const tomorrow = new Date()
    tomorrow.setDate(today.getDate() + 1)
    if (d.toDateString() === today.toDateString()) return `오늘 ${hm}`
    if (d.toDateString() === tomorrow.toDateString()) return `내일 ${hm}`
    return `${d.getMonth() + 1}월 ${d.getDate()}일 ${hm}`
  }
  // 예약 한 줄: 예약 글, 다음 실행, 켜기·끄기, 놓친 예약과 [지금 실행]
  function schedLine(sc, runNow) {
    if (!sc) return null
    const set = async (body) => { try { await api('/api/schedule', { key: sc.key, ...body }); tick() } catch (e) { toast(e.message) } }
    return h('div', { class: 'sched' },
      h('span', { class: `schip${sc.paused ? ' off' : ''}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), '예약 ', h('b', {}, sc.text)),
      h('span', { class: 'sub' }, sc.paused ? '꺼 둠' : `다음 실행 ${whenNext(sc.next)}`),
      h('button', { class: 'btn ghost sm', type: 'button', onclick: () => set({ paused: !sc.paused }) }, sc.paused ? '켜기' : '끄기'),
      sc.missed ? h('span', { class: 'smissed' }, `놓친 예약 ${sc.missed}번 (마지막 ${when(sc.missed_at)})`,
        h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { await set({ clear_missed: true }); runNow() } }, '지금 실행'),
        h('button', { class: 'btn ghost sm', type: 'button', onclick: () => set({ clear_missed: true }) }, '지우기')) : null,
      sc.note && !sc.missed ? h('span', { class: 'sub snote' }, sc.note) : null)
  }
  // 연결된 워크플로우: 앞이 없는 것부터 이어지는 것들을 나무 모양으로
  function chainView(flows) {
    const byId = Object.fromEntries(flows.map((x) => [x.flow.id, x]))
    const roots = flows.filter((x) => !x.flow.after && x.downstream?.length)
    if (!roots.length) return null
    const node = (x, how) => h('span', { class: 'cnode' },
      how && how !== 'success' ? h('small', { class: 'cwhen' }, WHEN[how]) : null,
      x.flow.schedule ? h('small', { class: 'csched' }, `예약 ${x.flow.schedule}`) : null,
      h('b', {}, x.flow.name))
    const walk = (x, how, seen) => {
      if (seen.has(x.flow.id)) return null
      seen.add(x.flow.id)
      const kids = (x.downstream || []).filter((d) => byId[d.id])
      return h('li', {}, node(x, how), kids.length ? h('ul', {}, kids.map((d) => walk(byId[d.id], d.when, seen))) : null)
    }
    return h('div', { class: 'chains' }, h('h3', {}, '이어지는 워크플로우'), h('ul', { class: 'ctree' }, roots.map((r) => walk(r, null, new Set()))))
  }

  async function refreshFlows() {
    let data
    try { data = await api('/api/flows') } catch { return }
    if (handsOn($('flows')) || !changed('flows', data)) return
    const nameOf = (id) => data.flows.find((x) => x.flow.id === id)?.flow.name || id
    const flowMenu = (e, flow, downstream) => window.HFViews?.menu?.(e, flow.name, [
      ['자세히', () => go(`#wf-${encodeURIComponent(flow.id)}`)],
      ['고치기', () => go(`#flowedit-${encodeURIComponent(flow.id)}`)],
      ['실행', () => runFlow(flow.id)],
      null,
      ['지우기', async () => { if (await window.HFEdit.removeFlow(flow.id, flow.name, downstream)) { changed('flows', null); refreshFlows() } }, { danger: true }],
    ])
    const rows = data.flows.map(({ flow, last_run: last, schedule: sc, downstream = [] }) =>
      h('div', { class: 'row', oncontextmenu: (e) => flowMenu(e, flow, downstream) },
        h('div', { class: 'grow' },
          h('a', { class: 'title tlink', href: `#wf-${encodeURIComponent(flow.id)}` }, flow.name),
          h('div', { class: 'sub' }, h('code', {}, flow.id), `  단계 ${flow.steps.length}개`),
          flow.after ? h('div', { class: 'sub flink' }, `← "${nameOf(flow.after.flow)}" 이(가) ${WHEN[flow.after.when] || '끝나면'} 이어서 시작`) : null,
          downstream.length ? h('div', { class: 'sub flink' }, `끝나면 → ${downstream.map((d) => `${d.name}${d.when !== 'success' ? ` (${WHEN[d.when]})` : ''}`).join(', ')}`) : null,
          schedLine(sc, () => runFlow(flow.id))),
        last
          ? h('button', { class: 'last', type: 'button', onclick: () => go(`#flow-${last.id}`), 'aria-label': `${flow.name} 마지막 실행 보기` },
              pill(last.waiting ? 'waiting' : last.status), h('span', { class: 'sub' }, when(last.started_at)))
          : h('span', { class: 'sub' }, '아직 안 돌림'),
        h('div', { class: 'racts' },
          h('a', { class: 'btn quiet linkbtn', href: `#wf-${encodeURIComponent(flow.id)}` }, '자세히'),
          h('a', { class: 'btn quiet linkbtn', href: `#flowedit-${encodeURIComponent(flow.id)}` }, '고치기'),
          h('button', { class: 'btn quiet danger-text', type: 'button', 'aria-label': `${flow.name} 지우기`, onclick: async () => { if (await window.HFEdit.removeFlow(flow.id, flow.name, downstream)) { changed('flows', null); refreshFlows() } } }, '지우기'),
          h('button', { class: 'btn ghost', type: 'button', disabled: last?.status === 'running', onclick: () => runFlow(flow.id) }, '실행'))))
    const problems = data.problems.map((p) => h('div', { class: 'problem' }, h('b', {}, p.file), h('span', {}, p.message)))
    const empty = h('div', { class: 'empty' },
      h('p', {}, '아직 워크플로우가 없어요. [+ 새 워크플로우] 로 Job 을 그래프에서 이어 만들어요.'))
    fill($('flows'), chainView(data.flows), ...(rows.length ? rows : [empty]), ...problems)
  }

  async function refreshFlowRuns() {
    let data
    try { data = await api('/api/flow-runs') } catch { return }
    if (handsOn($('flow-runs')) || !changed('flow-runs', [data.runs.map((r) => [r.id, r.status, r.waiting, r.flow_name, r.trigger_label, when(r.started_at), took(r.started_at, r.ended_at)]), sel.flowRun])) return
    const rows = data.runs.map((r) =>
      h('button', { class: `row run${r.id === sel.flowRun ? ' sel' : ''}`, type: 'button', onclick: () => go(`#flow-${r.id}`) },
        pill(r.waiting ? 'waiting' : r.status),
        h('span', { class: 'grow title' }, r.flow_name),
        r.trigger_label ? h('span', { class: 'tlabel' }, r.trigger_label) : null,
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
    if (st.kind === 'approve') return st.choice ? `고른 것: ${st.choice}` : ({ waiting: '나를 기다림', success: '승인함', failed: '거절함', pending: '앞 단계를 기다림', skipped: '건너뜀', stopped: '멈춤' }[st.status] || st.status)
    if (st.status === 'skipped' && st.note === '고르지 않은 갈래') return '건너뜀 (고르지 않은 갈래)'
    const t = st.run ? took(st.run.started_at, st.run.ended_at) : ''
    if (st.status === 'pending') return st.context === 'fresh' ? '앞 단계를 기다림, 새 대화' : '앞 단계를 기다림'
    const extra = [st.run?.resumed_from ? '대화 이어 감' : '', st.artifacts?.length ? `결과물 ${st.artifacts.length}` : ''].filter(Boolean).join(', ')
    return `${STATUS[st.status] || st.status}${t ? ` ${t}` : ''}${extra ? `, ${extra}` : ''}`
  }

  // DAG 그리기: 앞 단계가 없는 단계를 왼쪽에, needs 를 따라 오른쪽으로. 같은 줄의 단계는 동시에 돈다.
  function graph(steps, opts = {}) {
    const picked = opts.sel !== undefined ? opts.sel : sel.step
    const subOf = opts.sub || nodeSub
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
        // 갈림길 조건: 앞 단계 결과가 그 조건에 맞으면 진하게, 끝났는데 안 맞으면 흐리게
        const up = byId.get(n)
        const cond = st.when?.[n] || 'success'
        const met = up?.status === 'success' ? (cond === 'success' || cond === 'always' || (cond !== 'failure' && up.choice === cond))
          : up?.status === 'failed' ? (cond === 'failure' || cond === 'always') : false
        const dead = !met && ['success', 'failed', 'skipped'].includes(up?.status)
        edges.append(s('path', { d: `M${x1} ${y1} C${mx} ${y1} ${mx} ${y2} ${x2} ${y2}`, class: met ? 'edge done' : dead ? 'edge dead' : 'edge', 'marker-end': `url(#${met ? 'ah-done' : 'ah-todo'})` }))
        if (cond !== 'success') {
          const label = cond === 'failure' ? (up?.kind === 'approve' ? '거절하면' : '실패하면') : cond === 'always' ? '끝나면' : cond
          edges.append(s('text', { x: mx, y: (y1 + y2) / 2 - 7, class: `elabel c-${cond === 'failure' ? 'fail' : cond === 'always' ? 'always' : 'choice'}${dead ? ' dead' : ''}`, 'text-anchor': 'middle' }, label))
        }
      }
    }
    const nodes = steps.map((st) => {
      const p = pos.get(st.step_id)
      return h('button', {
        type: 'button',
        class: `node ${st.status}${picked === st.step_id ? ' sel' : ''}${opts.def ? ' def' : ''}`,
        style: `left:${p.x}px;top:${p.y}px;width:${W}px;height:${H}px`,
        'aria-label': `${st.title}, ${subOf(st)}`,
        onclick: () => (opts.pick || pickStep)(st.step_id),
      }, opts.def ? h('span', { class: `dicon k-${st.kind}`, 'aria-hidden': 'true' }, lineIcon(st.kind === 'approve' ? 'hand' : 'play', 14)) : icon(st.status), h('span', { class: 'ntext' }, h('b', {}, st.title), h('span', {}, subOf(st))))
    })
    return h('div', { class: 'graph-wrap' }, h('div', { class: 'graph', style: `width:${width}px;height:${height}px` }, edges, ...nodes))
  }

  function progress(steps) {
    // 끝난 것: 성공, 처리된 실패(실패 갈래로 감), 고르지 않은 갈래(건너뜀)
    const done = steps.filter((st) => ['success', 'failed', 'skipped'].includes(st.status)).length
    const skipped = steps.filter((st) => st.status === 'skipped' && st.note === '고르지 않은 갈래').length
    const text = `${steps.length}단계 중 ${done}단계 끝${skipped ? ` (고르지 않은 갈래 ${skipped}개 건너뜀)` : ''}`
    return h('div', { class: 'progress' },
      h('div', { class: 'bar', role: 'img', 'aria-label': text }, steps.map((st) => h('span', { class: `seg ${st.status}` }))),
      h('span', { class: 'sub' }, text))
  }

  // 승인 칸: 앞 단계들의 결과를 보여 주고 승인·거절을 받는다
  function approvalCard(st, steps, runId) {
    const noteId = `note-${st.step_id}`
    const note = h('textarea', { id: noteId, rows: 2, 'data-step': st.step_id, placeholder: '거절하면 이 메모가 이유로 남아요' })
    const before = st.needs.map((n) => steps.find((x) => x.step_id === n)).filter(Boolean)
    return h('div', { class: 'approve' },
      h('div', { class: 'approve-head' }, pill('waiting'), h('span', { class: 'sub' }, `${when(st.started_at)}부터`)),
      h('h3', {}, st.message || '다음으로 넘어갈까요?'),
      before.length ? h('ul', { class: 'before' }, before.map((b) =>
        h('li', {}, icon(b.status, 18), h('span', {}, h('b', {}, b.title), h('span', { class: 'sub' }, cut(b.run?.result || b.note || nodeSub(b), 220)))))) : null,
      ...before.filter((b) => b.artifacts?.length).map((b) =>
        h('details', { class: 'preview', open: true }, h('summary', {}, `${b.title} 결과물 미리 보기`), artifactsBlock(`approve-${st.step_id}-${b.step_id}`, b.artifacts))),
      h('label', { for: noteId, class: 'sub' }, '메모'),
      note,
      st.choices?.length
        ? h('div', { class: 'actions' }, st.choices.map((c, i) => h('button', { class: i ? 'btn ghost' : 'btn', type: 'button', onclick: () => decide(runId, st.step_id, true, note.value, c) }, c)))
        : h('div', { class: 'actions' },
            h('button', { class: 'btn', type: 'button', onclick: () => decide(runId, st.step_id, true, note.value) }, '승인'),
            h('button', { class: 'btn ghost', type: 'button', title: steps.some((x) => x.needs.includes(st.step_id) && x.when?.[st.step_id] === 'failure') ? '거절하면 거절 갈래로 가요' : '거절하면 워크플로우가 멈춰요', onclick: () => decide(runId, st.step_id, false, note.value) }, '거절')))
  }

  async function decide(runId, step, ok, note, choice = null) {
    try {
      await api(`/api/flow-runs/${runId}/decide`, { step, ok, note, choice })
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
    const want = sel.flowRun
    let data
    try { data = await api(`/api/flow-runs/${want}`) } catch (e) { if (sel.flowRun === want) toast(e.message); return }
    if (sel.flowRun !== want) return
    const fr = data.flow_run
    const steps = data.steps
    shownFlow = fr
    const box = $('flow-detail')
    box.hidden = false
    // 고른 단계의 진행 기록: 워크플로우 쪽 데이터가 그대로여도 그 Job 이 도는 동안은 새로 읽는다
    if (sel.step) {
      const st = steps.find((x) => x.step_id === sel.step)
      if (st?.run_id && (!shownStep || shownStep.id !== st.run_id || shownStep.status === 'running')) refreshStepDetail(st)
    }
    if (!changed('flow', [data, sel.step])) return
    const waiting = steps.filter((st) => st.status === 'waiting')
    // 다시 그려도 쓰던 메모가 지워지지 않게
    const kept = {}
    for (const t of box.querySelectorAll('textarea[data-step]')) kept[t.dataset.step] = { v: t.value, f: document.activeElement === t }
    box.hidden = false
    fill(box,
      h('div', { class: 'dhead' },
        h('h2', {}, fr.flow_name),
        pill(waiting.length ? 'waiting' : fr.status),
        h('a', { class: 'more', href: `#wf-${encodeURIComponent(fr.flow_id)}` }, '워크플로우 자세히'),
        fr.status === 'running' ? h('button', { class: 'btn ghost', type: 'button', onclick: () => stopFlow(fr.id) }, '멈추기') : null),
      h('dl', { class: 'meta' }, item('실행', `#${fr.id}`), item('누가', fr.trigger_label || '사람'), item('시작', when(fr.started_at)), item('걸린 시간', took(fr.started_at, fr.ended_at))),
      data.upstream ? h('details', { class: 'tmore' }, h('summary', {}, '앞 워크플로우에서 넘어온 것 (첫 단계 지시문 앞에 붙음)'), h('pre', { class: 'upstream' }, data.upstream)) : null,
      progress(steps),
      fr.error ? h('p', { class: 'error' }, fr.error) : null,
      graph(steps),
      ...waiting.map((st) => approvalCard(st, steps, fr.id)),
      h('p', { class: 'sub' }, '단계를 누르면 그 Job 의 진행 기록이 아래에 보여요.'))
    for (const t of box.querySelectorAll('textarea[data-step]')) {
      const k = kept[t.dataset.step]
      if (k) { t.value = k.v; if (k.f) t.focus() }
    }
  }

  function pickStep(stepId) {
    sel.step = stepId
    shownStep = null
    // 같은 단계를 다시 고르거나 다른 단계를 거쳐 돌아와도 다시 그리게 (지난번과 같은 데이터라 건너뛰지 않게)
    changed('flow', null)
    changed('step', null)
    const box = $('step-detail')
    box.hidden = false
    box.replaceChildren(h('p', { class: 'sub' }, 'Job 을 아직 시작하지 않았거나 Job 이 아닌 단계예요.'))
    refreshFlowDetail()
  }

  async function refreshStepDetail(st) {
    let data, arts
    try { [data, arts] = await Promise.all([api(`/api/runs/${st.run_id}`), api(`/api/runs/${st.run_id}/artifacts`)]) } catch { return }
    if (sel.step !== st.step_id) return
    shownStep = data.run
    const box = $('step-detail')
    box.hidden = false
    paintRun(box, 'step', [data, arts], () => runView(data, { title: `${st.title} 단계`, jobLink: true, artifacts: arts.artifacts }), data.run)
  }

  // ── Job·워크플로우 상세 보기 ──

  const secs = (n) => (n >= 3600 ? `${Math.floor(n / 3600)}시간 ${Math.round((n % 3600) / 60)}분` : n >= 60 ? `${Math.floor(n / 60)}분 ${n % 60}초` : `${n}초`)
  const usd = (c) => (c != null ? `$${c.toFixed(c >= 1 ? 2 : 4)}` : '-')
  // 최근 실행 요약 칸
  function statTiles(stt, label) {
    if (!stt?.runs) return h('p', { class: 'sub' }, '아직 끝난 실행이 없어요.')
    const rate = Math.round((stt.success / stt.runs) * 100)
    const tile = (k, v, cls) => h('div', { class: `dtile${cls ? ` ${cls}` : ''}` }, h('span', { class: 'dk' }, k), h('b', {}, v))
    return h('div', { class: 'dtiles', 'aria-label': label },
      tile('실행', `${stt.runs}번`), tile('성공', `${stt.success}번 (${rate}%)`, rate < 80 ? 'warn' : 'ok'), tile('실패·멈춤', `${stt.failed}번`, stt.failed ? 'warn' : ''),
      tile('평균 걸린 시간', secs(stt.avg_secs)), tile('비용 합', usd(stt.cost)))
  }
  const sect = (title, ...kids) => h('section', { class: 'dsec' }, h('h3', {}, title), ...kids)
  const chips = (list, cls = '') => (list?.length ? h('div', { class: 'dchips' }, list.map((t) => h('code', { class: `dchip ${cls}` }, t))) : h('span', { class: 'sub' }, '없음'))
  function runRows(runs, href, title) {
    if (!runs.length) return h('p', { class: 'sub' }, '아직 실행한 적이 없어요.')
    return h('div', { class: 'list' }, runs.map((r) =>
      h('a', { class: 'row run', href: href(r) },
        pill(r.waiting ? 'waiting' : r.status),
        h('span', { class: 'grow title' }, title(r)),
        r.trigger_label || r.trigger === 'schedule' ? h('span', { class: 'tlabel' }, r.trigger_label || '예약') : null,
        r.cost_usd != null ? h('span', { class: 'sub nowrap' }, usd(r.cost_usd)) : null,
        h('span', { class: 'sub nowrap' }, `${when(r.started_at)}, ${took(r.started_at, r.ended_at)}`))))
  }

  async function refreshJobInfo() {
    const want = sel.jobInfo
    let d
    try { d = await api(`/api/job/info?id=${encodeURIComponent(want)}`) } catch (e) {
      if (sel.jobInfo !== want) return
      $('job-info').hidden = false
      fill($('job-info'), h('div', { class: 'dhead' }, h('a', { class: 'more', href: '#jobs' }, '← Job 목록'), h('h2', {}, want)), h('p', { class: 'error' }, e.message))
      return
    }
    if (sel.jobInfo !== want || handsOn($('job-info')) || !changed('jobinfo', d)) return
    const j = d.job
    const box = $('job-info')
    box.hidden = false
    const running = d.runs[0]?.status === 'running'
    const how = [j.model, j.effort].filter(Boolean).join(' · ') || '기본 모델'
    fill(box,
      h('a', { class: 'more dback', href: '#jobs' }, '← Job 목록'),
      h('div', { class: 'dhead' },
        h('h2', {}, j.name), h('code', { class: 'sub' }, j.id),
        d.runs[0] ? h('a', { class: 'last', href: `#run-${d.runs[0].id}` }, pill(d.runs[0].status), h('span', { class: 'sub' }, `마지막 ${when(d.runs[0].started_at)}`)) : h('span', { class: 'sub' }, '아직 안 돌림'),
        h('span', { class: 'dacts' },
          h('button', { class: 'btn quiet', type: 'button', onclick: async () => { if (await window.HFEdit.editJob(j.id)) { changed('jobinfo', null); refreshJobInfo() } } }, '고치기'),
          h('button', { class: 'btn quiet danger-text', type: 'button', onclick: async () => { if (await window.HFEdit.deleteJob(j.id, j.name)) go('#jobs') } }, '지우기'),
          h('button', { class: 'btn', type: 'button', disabled: running, onclick: () => runJob(j.id) }, running ? '도는 중' : '실행'))),
      schedLine(d.schedule, () => runJob(j.id)),
      sect('최근 30번', statTiles(d.stats, '최근 실행 요약')),
      sect('어떻게 도나',
        h('dl', { class: 'meta dmeta' },
          item('일할 폴더', j.folder ? h('code', {}, HF.tilde(j.folder)) : '부를 세션의 폴더'),
          item('부를 세션', d.session
            ? h('span', {}, h('a', { href: `#session-${d.session.sid}` }, d.session.title || d.session.sid.slice(0, 8)), d.session.exists ? ' (그 대화를 복사해 이어 가요)' : h('span', { class: 'warn-text' }, ' (대화 기록이 없어 새로 시작해요)'))
            : '없음 (새 대화로 시작)'),
          item(d.session ? '세션이 없을 때 모델' : '모델', how),
          item('시간 제한', `${Math.round(j.timeout_secs / 60)}분`),
          item('실패하면', j.retry ? `${j.retry}번 다시 해 봄` : '다시 하지 않음'),
          item('확인 명령', j.check ? h('code', {}, j.check) : '없음'),
          item('결과물', j.artifacts.length ? chips(j.artifacts) : '모으지 않음'),
          item('묻지 않고 쓸 도구', chips(j.tools)),
          item('막는 도구', chips(j.deny, 'deny')))),
      sect('지시문', h('pre', { class: 'dprompt' }, j.prompt)),
      sect('쓰이는 워크플로우', d.used_in.length
        ? h('ul', { class: 'dused' }, d.used_in.map((f) => h('li', {}, h('a', { href: `#wf-${encodeURIComponent(f.id)}` }, f.name), h('span', { class: 'sub' }, `  단계 ${f.steps.join(', ')}`))))
        : h('p', { class: 'sub' }, '워크플로우에서 쓰지 않아요. 혼자 돌리거나 예약으로 돌아요.')),
      d.artifacts?.list?.length ? sect(`마지막 성공의 결과물 (실행 #${d.artifacts.run})`, artifactsBlock(`jobinfo-${j.id}`, d.artifacts.list)) : null,
      sect('최근 실행', runRows(d.runs, (r) => `#run-${r.id}`, (r) => `#${r.id}${r.error ? ` · ${r.error}` : ''}`)))
  }

  async function refreshFlowInfo() {
    const want = sel.flowInfo
    let d
    try { d = await api(`/api/flow/info?id=${encodeURIComponent(want)}`) } catch (e) {
      if (sel.flowInfo !== want) return
      $('flow-info').hidden = false
      fill($('flow-info'), h('div', { class: 'dhead' }, h('a', { class: 'more', href: '#flows' }, '← 워크플로우 목록'), h('h2', {}, want)), h('p', { class: 'error' }, e.message))
      return
    }
    if (sel.flowInfo !== want || handsOn($('flow-info')) || !changed('flowinfo', [d, sel.infoStep])) return
    const f = d.flow
    const box = $('flow-info')
    box.hidden = false
    const running = d.runs[0]?.status === 'running'
    const jobName = (s) => (s.kind === 'approve' ? '승인' : d.jobs[s.job]?.name || s.job)
    const OVR = { session: '부를 세션', folder: '폴더', model: '모델', effort: 'effort' }
    const overrides = (s) => Object.keys(OVR).filter((k) => s[k])
    // 그래프용 단계 (정의라 상태 없음)
    const gsteps = f.steps.map((s) => ({ step_id: s.id, needs: s.needs, when: s.when || {}, status: 'pending', kind: s.kind, title: jobName(s), s }))
    const condText = (s, n) => { const c = s.when?.[n]; const up = f.steps.find((x) => x.id === n); return !c ? '' : c === 'failure' ? (up?.kind === 'approve' ? ' (거절하면)' : ' (실패하면)') : c === 'always' ? ' (끝나면)' : ` ("${c}" 고르면)` }
    const needsText = (s) => s.needs.map((n) => `${n}${condText(s, n)}`).join(', ')
    const subOf = (g) => {
      const s = g.s
      if (s.kind === 'approve') { if (s.choices?.length) return `보기: ${s.choices.join(' · ')}`; const m = s.message || '다음으로 넘어갈까요?'; return m.length > 40 ? `${m.slice(0, 40)}…` : m }
      const o = overrides(s)
      return [s.id, o.length ? `이 단계만: ${o.map((k) => OVR[k]).join('·')}` : null, s.context === 'fresh' ? '새 대화' : null].filter(Boolean).join(' · ')
    }
    const pickInfo = (id) => { sel.infoStep = sel.infoStep === id ? null : id; changed('flowinfo', null); refreshFlowInfo() }
    const st = f.steps.find((s) => s.id === sel.infoStep)
    const stepCard = (s) => {
      if (s.kind === 'approve') {
        const out = f.steps.filter((x) => x.needs.includes(s.id))
        return h('div', { class: 'dstep' }, h('h4', {}, lineIcon('hand', 15), ` 승인 칸 · ${s.id}`), h('p', {}, s.message || '다음으로 넘어갈까요?'),
          s.choices?.length ? h('div', { class: 'dchips' }, h('span', { class: 'sub' }, '보기 버튼'), ...s.choices.map((c) => h('span', { class: 'dchip' }, c))) : null,
          out.length ? h('ul', { class: 'dused' }, out.map((x) => h('li', {}, `${condText(x, s.id).replace(/^ \(|\)$/g, '') || (s.choices?.length ? '무엇을 고르든' : '승인하면')} → ${jobName(x)} (${x.id})`))) : null,
          h('p', { class: 'sub' }, `앞 단계: ${needsText(s) || '없음'}. ${s.choices?.length ? '사람이 고른 보기의 갈래만 돌고 나머지는 건너뛰어요.' : '승인하면 다음 단계로, 거절하면 (거절 갈래가 없으면) 워크플로우가 멈춰요.'} 메모와 고른 보기는 다음 단계에 전해져요.`))
      }
      const j = d.jobs[s.job] || {}
      const val = (k, base) => (s[k] ? h('span', {}, h('b', {}, k === 'session' && s[k] === 'none' ? '부르지 않음' : k === 'folder' ? HF.tilde(s[k]) : s[k]), h('span', { class: 'sub' }, ' (이 단계만)')) : base)
      return h('div', { class: 'dstep' },
        h('h4', {}, lineIcon('play', 14), ` ${jobName(s)} · ${s.id}`, h('a', { class: 'more', href: `#job-${encodeURIComponent(s.job)}` }, 'Job 자세히')),
        h('dl', { class: 'meta dmeta' },
          item('앞 단계', needsText(s) || '없음 (처음에 시작)'),
          item('대화', s.context === 'fresh' ? '새 대화로 시작' : s.needs.length ? '앞 단계 대화를 이어 감' : '새 대화로 시작'),
          item('부를 세션', val('session', j.session ? j.session.slice(0, 8) : '없음')),
          item('폴더', val('folder', j.folder ? HF.tilde(j.folder) : '부를 세션의 폴더')),
          item('모델·effort', s.model || s.effort ? h('span', {}, h('b', {}, [s.model || j.model, s.effort || j.effort].filter(Boolean).join(' · ')), h('span', { class: 'sub' }, ' (이 단계만)')) : [j.model, j.effort].filter(Boolean).join(' · ') || '기본 모델')),
        j.prompt ? h('pre', { class: 'dprompt short' }, j.prompt) : null)
    }
    fill(box,
      h('a', { class: 'more dback', href: '#flows' }, '← 워크플로우 목록'),
      h('div', { class: 'dhead' },
        h('h2', {}, f.name), h('code', { class: 'sub' }, f.id),
        d.runs[0] ? h('a', { class: 'last', href: `#flow-${d.runs[0].id}` }, pill(d.runs[0].waiting ? 'waiting' : d.runs[0].status), h('span', { class: 'sub' }, `마지막 ${when(d.runs[0].started_at)}`)) : h('span', { class: 'sub' }, '아직 안 돌림'),
        h('span', { class: 'dacts' },
          h('a', { class: 'btn quiet linkbtn', href: `#flowedit-${encodeURIComponent(f.id)}` }, '고치기'),
          h('button', { class: 'btn quiet danger-text', type: 'button', onclick: async () => { if (await window.HFEdit.removeFlow(f.id, f.name, d.downstream)) go('#flows') } }, '지우기'),
          h('button', { class: 'btn', type: 'button', disabled: running, onclick: () => runFlow(f.id) }, running ? '도는 중' : '실행'))),
      schedLine(d.schedule, () => runFlow(f.id)),
      d.upstream ? h('p', { class: 'sub flink' }, '← ', h('a', { href: `#wf-${encodeURIComponent(d.upstream.id)}` }, d.upstream.name), ` 이(가) ${WHEN[d.upstream.when] || '끝나면'} 이어서 시작`) : null,
      d.downstream.length ? h('p', { class: 'sub flink' }, '끝나면 → ', ...d.downstream.flatMap((x, i) => [i ? ', ' : '', h('a', { href: `#wf-${encodeURIComponent(x.id)}` }, x.name), x.when !== 'success' ? ` (${WHEN[x.when]})` : ''])) : null,
      sect('최근 30번', statTiles(d.stats, '최근 실행 요약')),
      sect(`단계 ${f.steps.length}개`,
        graph(gsteps, { def: true, sel: sel.infoStep, sub: subOf, pick: pickInfo }),
        st ? stepCard(st) : h('p', { class: 'sub' }, '단계를 누르면 그 단계가 어떻게 도는지(쓰는 Job, 이 단계만 바꾼 설정, 지시문)가 여기에 보여요. 같은 줄의 단계는 동시에 돌아요.')),
      sect('최근 실행', runRows(d.runs, (r) => `#flow-${r.id}`, (r) => `#${r.id}${r.error ? ` · ${r.error}` : ''}`)))
  }

  // ── Job ──


  // Job 이 어떻게 시작하나: 부를 세션(있으면 그 대화를 복사해 이어 감), 없을 때 쓸 모델·effort
  function jobRunLine(job, ses) {
    const how = [job.model, job.effort].filter(Boolean).join(' · ')
    if (!job.session) return how ? h('div', { class: 'sub' }, `모델: ${how}`) : null
    const name = ses?.title || job.session.slice(0, 8)
    return h('div', { class: 'sub' }, `부를 세션: ${name}`,
      ses && !ses.exists ? h('span', { class: 'warn-text' }, ' (대화 기록이 없어 새로 시작해요)') : null,
      `  ·  세션이 없으면 ${how || '기본 모델'}`)
  }

  async function refreshJobs() {
    let data
    try { data = await api('/api/jobs') } catch { return }
    if (handsOn($('jobs')) || !changed('jobs', data)) return
    const jobMenu = (e, job) => window.HFViews?.menu?.(e, job.name, [
      ['자세히', () => go(`#job-${encodeURIComponent(job.id)}`)],
      ['고치기', async () => { if (await window.HFEdit.editJob(job.id)) { changed('jobs', null); refreshJobs() } }],
      ['실행', () => runJob(job.id)],
      null,
      ['지우기', async () => { if (await window.HFEdit.deleteJob(job.id, job.name)) { changed('jobs', null); refreshJobs() } }, { danger: true }],
    ])
    const rows = data.jobs.map(({ job, last_run: last, schedule: sc, session: ses }) =>
      h('div', { class: 'row', oncontextmenu: (e) => jobMenu(e, job) },
        h('div', { class: 'grow' },
          h('a', { class: 'title tlink', href: `#job-${encodeURIComponent(job.id)}` }, job.name),
          h('div', { class: 'sub' }, h('code', {}, job.id), `  ${job.folder || '부를 세션의 폴더에서 일해요'}`),
          jobRunLine(job, ses),
          job.artifacts.length ? h('div', { class: 'sub' }, `결과물: ${job.artifacts.join(', ')}`) : null,
          schedLine(sc, () => runJob(job.id))),
        last
          ? h('button', { class: 'last', type: 'button', onclick: () => go(`#run-${last.id}`), 'aria-label': `${job.name} 마지막 실행 보기` }, pill(last.status), deniedTag(last), h('span', { class: 'sub' }, when(last.started_at)))
          : h('span', { class: 'sub' }, '아직 안 돌림'),
        h('div', { class: 'racts' },
          h('a', { class: 'btn quiet linkbtn', href: `#job-${encodeURIComponent(job.id)}` }, '자세히'),
          h('button', { class: 'btn quiet', type: 'button', onclick: async () => { if (await window.HFEdit.editJob(job.id)) { changed('jobs', null); refreshJobs() } } }, '고치기'),
          h('button', { class: 'btn quiet danger-text', type: 'button', 'aria-label': `${job.name} 지우기`, onclick: async () => { if (await window.HFEdit.deleteJob(job.id, job.name)) { changed('jobs', null); refreshJobs() } } }, '지우기'),
          h('button', { class: 'btn ghost', type: 'button', disabled: last?.status === 'running', onclick: () => runJob(job.id) }, '실행'))))
    const problems = data.problems.map((p) => h('div', { class: 'problem' }, h('b', {}, p.file), h('span', {}, p.message)))
    const empty = h('div', { class: 'empty' },
      h('p', {}, '아직 Job 이 없어요. [+ 새 Job] 으로 Claude 에게 맡길 일을 만들어요.'))
    $('jobs').replaceChildren(...(rows.length ? rows : [empty]), ...problems)
  }

  async function refreshRuns() {
    let data
    try { data = await api('/api/runs') } catch { return }
    if (handsOn($('runs')) || !changed('runs', [data.runs.map((r) => [r.id, r.status, r.job_name, r.trigger, r.denied, when(r.started_at), took(r.started_at, r.ended_at)]), sel.run])) return
    const rows = data.runs.map((r) =>
      h('button', { class: `row run${r.id === sel.run ? ' sel' : ''}`, type: 'button', onclick: () => go(`#run-${r.id}`) },
        pill(r.status),
        h('span', { class: 'grow title' }, r.job_name),
        deniedTag(r),
        r.trigger === 'schedule' ? h('span', { class: 'tlabel' }, '예약') : null,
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

  const KIND = { start: '시작', text: '에이전트', tool: '도구', tool_result: '결과', result: '마지막 답', fleet: '실행기', stderr: '오류 출력', denied: '권한 막힘' }
  // 권한이 없어 막힌 도구 (Claude 가 오류 없이 끝나도 하려던 일을 못 했을 수 있다)
  const deniedOf = (r) => { try { return r?.denied ? JSON.parse(r.denied) : [] } catch { return [] } }
  const deniedTag = (r) => { const n = deniedOf(r).length; return n ? h('span', { class: 'tlabel warn', title: '권한이 없어 막힌 도구가 있어요. 실행 화면에서 볼 수 있어요' }, `권한 막힘 ${n}`) : null }

  // 권한 막힘 칸: 무엇이 막혔고, Job 의 허용 도구에 무엇을 넣으면 되는지
  function deniedBlock(r) {
    const items = deniedOf(r)
    const rules = [...new Set(items.map((x) => x.rule))]
    const text = rules.join(', ')
    return h('div', { class: 'denywarn' },
      h('p', {}, h('b', {}, `권한이 없어 막힌 것 ${items.length}개`), ' — Job 은 옆에서 허락할 사람이 없어, 허용 도구에 없는 일은 막혀요. 에이전트가 오류 없이 끝나도 하려던 일을 못 했을 수 있어요.'),
      h('ul', {}, items.map((x) => h('li', {}, h('span', {}, x.tool), x.target ? h('code', {}, x.target) : null))),
      h('p', { class: 'sub' }, '허락하려면 Job 의 [고치기] → 허용 도구에 이것을 더해요'),
      h('div', { class: 'copy' }, h('code', {}, text), h('button', { class: 'btn ghost', type: 'button', onclick: (ev) => copy(text, ev.currentTarget) }, '복사')))
  }

  // Job 실행 하나의 내용 (Job 화면과 워크플로우의 단계 아래에 같이 쓴다)
  function runView(data, { title, jobLink, artifacts } = {}) {
    const r = data.run
    const resume = r.session_id ? `cd ${shq(r.folder)} && claude --resume ${r.session_id}` : null
    const events = h('ol', { class: 'events' }, data.events.map((e) =>
      h('li', { class: `ev ${e.kind}${e.ok === false ? ' bad' : ''}` }, h('span', { class: 'kind' }, KIND[e.kind] || e.kind), h('span', { class: 'etext' }, e.text))))
    return [
      h('div', { class: 'dhead' },
        h('h2', {}, title || r.job_name),
        pill(r.status),
        deniedTag(r),
        r.status === 'running' ? h('button', { class: 'btn ghost', type: 'button', onclick: () => stopRun(r.id) }, '멈추기') : null,
        jobLink ? h('a', { class: 'more', href: `#run-${r.id}` }, 'Job 화면에서 보기') : null,
        h('a', { class: 'more', href: `#job-${encodeURIComponent(r.job_id)}` }, 'Job 자세히')),
      h('dl', { class: 'meta' },
        item('실행', `#${r.id}`),
        item('시작', when(r.started_at)),
        item('걸린 시간', took(r.started_at, r.ended_at)),
        item('시도', `${r.attempt}번째`),
        item('대화', r.resumed_from ? '앞 단계에서 이어 감' : '새로 시작'),
        r.cost_usd != null ? item('비용', `$${r.cost_usd.toFixed(4)}`) : null),
      r.error ? h('p', { class: 'error' }, r.error) : null,
      deniedOf(r).length ? deniedBlock(r) : null,
      r.result ? block('에이전트의 마지막 답', h('p', { class: 'result' }, r.result)) : null,
      artifacts?.length ? block(`결과물 ${artifacts.length}개`, artifactsBlock(`run-${r.id}`, artifacts)) : null,
      r.check_ok != null ? block(r.check_ok ? '확인 명령 통과' : '확인 명령 실패', r.check_output ? h('pre', {}, r.check_output) : null) : null,
      resume ? block('이어서 대화하기', h('div', { class: 'copy' }, h('code', {}, resume), h('button', { class: 'btn ghost', type: 'button', onclick: (ev) => copy(resume, ev.currentTarget) }, '복사'))) : null,
      block('진행 기록', r.pruned_at && !data.events.length
        ? h('p', { class: 'sub' }, `보관 기간이 지나 ${when(r.pruned_at)}에 진행 기록과 결과물 사본을 지웠어요 (설정 → 기록 보관)`)
        : events),
    ]
  }

  // 실행 하나를 그린다. 진행 기록은 맨 아래를 보던 때(또는 처음)만 맨 아래로 따라가고, 위로 올려 읽던 중이면 그 자리에 둔다.
  // 그 안에서 글을 고르는 중이면 이번에는 다시 그리지 않는다 (고른 것이 풀리지 않게, 다음 차례에 그린다)
  function paintRun(box, key, sig, build, run) {
    if (selecting(box)) return
    if (!changed(key, sig)) return
    const old = box.querySelector('.events')
    const first = !old
    const atBottom = old ? old.scrollHeight - old.scrollTop - old.clientHeight < 40 : true
    const top = old ? old.scrollTop : 0
    const open = {}
    for (const d of box.querySelectorAll('details[data-k]')) open[d.dataset.k] = d.open
    box.replaceChildren(...build())
    for (const d of box.querySelectorAll('details[data-k]')) if (d.dataset.k in open) d.open = open[d.dataset.k]
    const ev = box.querySelector('.events')
    if (!ev) return
    if ((first || atBottom) && run.status === 'running') ev.scrollTop = ev.scrollHeight
    else if (!first) ev.scrollTop = top
  }

  async function refreshDetail() {
    if (!sel.run) return
    const want = sel.run
    let data, arts
    try { [data, arts] = await Promise.all([api(`/api/runs/${want}`), api(`/api/runs/${want}/artifacts`)]) } catch (e) { if (sel.run === want) toast(e.message); return }
    if (sel.run !== want) return
    shownRun = data.run
    const box = $('detail')
    box.hidden = false
    paintRun(box, 'run', [data, arts], () => runView(data, { artifacts: arts.artifacts }), data.run)
  }

  // ── 워크스페이스 (기기 고르기) ──
  // 기기를 바꾸면 화면이 들고 있던 선택·캐시를 버리고 새로 연다 (그 기기의 같은 화면 첫머리로)
  function switchDevice(id, hash) {
    try { if (id) localStorage.setItem('hfdevice', id); else localStorage.removeItem('hfdevice') } catch { /* 이번만 */ }
    const base = { live: '#live', tasks: '#tasks', sessions: '#sessions', flows: '#flows', jobs: '#jobs', para: '#para', settings: '#settings' }[sel.view] || '#live'
    location.hash = hash ?? base
    location.reload()
  }
  let devicePeers = []
  let deviceState = null // [on|off, 말]
  async function openDeviceWindow() {
    try {
      const r = await api('/api/remote/op', { op: 'connect', id: device }, { local: true, timeout: 60000 })
      if (r?.url) window.open(`${r.url}${location.hash}`, '_blank')
    } catch (e) { toast(e.message) }
  }
  async function renderDevices() {
    const box = $('ws')
    if (!box) return
    let v
    try { v = await api('/api/remote', null, { local: true }) } catch { return }
    devicePeers = (v.peers || []).filter((p) => p.via !== 'url')
    // 주소로 받은 기기(네이티브 앱의 칸)는 여기서 되돌리지 않는다 (다시 불러도 주소가 그대로라 끝없이 돈다)
    if (device && !devParam && !devicePeers.some((p) => p.id === device)) { switchDevice(null); return }
    box.hidden = !devicePeers.length
    if (!changed('ws', JSON.stringify([devicePeers.map((p) => [p.id, p.name]), device]))) return
    const pick = h('select', { id: 'ws-select', 'aria-label': '볼 기기', onchange: (e) => switchDevice(e.target.value || null) },
      h('option', { value: '' }, '이 Mac'), devicePeers.map((p) => h('option', { value: p.id, selected: p.id === device }, p.name)))
    fill(box, h('label', { class: 'wslabel', for: 'ws-select' }, '기기', h('span', { id: 'ws-dot', class: 'rdot', role: 'img', hidden: true })), pick)
    wsDot()
  }
  async function renderDeviceBar() {
    const bar = $('ws-bar')
    document.body.classList.toggle('ws-remote', !!device)
    if (!device) { bar.hidden = true; return }
    try {
      // 값이 있어야 답하는 주소로 확인한다 (/api/status 는 값 없이도 답해서, 연결을 거둔 기기도 연결됨으로 보였다)
      await api(`/api/peer/${encodeURIComponent(device)}/projects`, null, { local: true, timeout: 15000 })
      deviceState = ['on', '연결됨']
    } catch (e) { deviceState = ['off', `끊김 — ${e.message}`] }
    wsDot()
    const name = devicePeers.find((p) => p.id === device)?.name || '다른 기기'
    if (!changed('ws-bar', JSON.stringify([name, deviceState]))) return
    // 보는 기기는 사이드바 기기 칸에 보이므로, 띠는 끊겼을 때만 (화면이 멈춘 이유와 돌아갈 길)
    bar.hidden = deviceState[0] === 'on'
    if (bar.hidden) { bar.replaceChildren(); return }
    fill(bar,
      h('span', { class: 'rdot warn', 'aria-hidden': 'true' }),
      h('span', { class: 'wsbar-t' }, h('b', {}, name), ` 연결이 끊겼어요 — ${deviceState[1].replace(/^끊김 — /, '')}`),
      h('span', { class: 'grow' }),
      h('button', { class: 'btn sm', type: 'button', onclick: () => switchDevice(null) }, '이 Mac 으로'))
  }
  // 사이드바 기기 칸의 연결 점: 이 Mac 이면 없음, 다른 기기면 연결됨(초록)·끊김(주황)
  function wsDot() {
    const dot = $('ws-dot')
    if (!dot) return
    dot.hidden = !device || !deviceState
    dot.className = `rdot${deviceState?.[0] === 'on' ? ' on' : ' warn'}`
    dot.title = deviceState?.[0] === 'on' ? '연결됨' : '연결 끊김'
    dot.setAttribute('aria-label', dot.title)
  }
  // 나를 기다리는 일(이 Mac 것)을 누르면 이 Mac 으로 돌아가 그 세션을 연다
  $('waiting').addEventListener('click', (e) => {
    const a = e.target.closest?.('a[href^="#"]')
    if (device && a) { e.preventDefault(); switchDevice(null, a.getAttribute('href')) }
  }, true)

  // ── 2초마다 새로 읽기 ──

  let busy = false
  let again = false // 새로 읽는 중에 주소가 바뀌면, 끝나자마자 한 번 더 읽는다 (바뀐 화면이 2초 늦게 보이지 않게)
  async function tick() {
    // Mac 앱이 이 화면을 안 보이는 탭에 두면(hfPaused) 새로 읽지 않는다. 다시 보이면 앱이 hfWake 로 바로 한 번 읽게 한다
    if (window.hfPaused) return
    if (busy) { again = true; return }
    busy = true
    try {
      const jobs = [refreshStatus(), refreshWaiting()]
      if (sel.view === 'flows' && sel.flowInfo) {
        jobs.push(refreshFlowInfo())
      } else if (sel.view === 'jobs' && sel.jobInfo) {
        jobs.push(refreshJobInfo())
      } else if (sel.view === 'flows') {
        jobs.push(refreshFlows(), refreshFlowRuns())
        if (sel.flowRun && (!shownFlow || shownFlow.status === 'running')) jobs.push(refreshFlowDetail())
      } else if (sel.view === 'jobs') {
        jobs.push(refreshJobs(), refreshRuns())
        if (sel.run && (!shownRun || shownRun.status === 'running')) jobs.push(refreshDetail())
      } else if (sel.view === 'live') {
        jobs.push(window.HFViews.live.tick(sel.assign))
      } else if (sel.view === 'tasks') {
        jobs.push(window.HFViews.tasks.tick(sel.task))
      } else if (sel.view === 'sessions') {
        jobs.push(window.HFViews.sessions.tick(sel.session))
      } else if (sel.view === 'para') {
        jobs.push(window.HFViews.para.tick(sel.paraProject))
      } else if (sel.view === 'settings') {
        jobs.push(window.HFViews.settings.tick())
      } else if (sel.view === 'extensions') {
        jobs.push(window.HFViews.extensions.tick())
      } else if (sel.view === 'github') {
        jobs.push(window.HFViews.github.tick())
      } else if (sel.view === 'presets') {
        jobs.push(window.HFViews.presets.tick(sel.presetAct, sel.presetId))
      }
      // MCP 연결 확인(claude mcp get)은 느릴 수 있어 이 차례를 붙잡지 않게 따로 돈다
      window.HFViews.mcpDot()
      await Promise.all(jobs)
    } finally {
      busy = false
      if (again) { again = false; tick() }
    }
  }

  // 현황·PARA 화면(fleet.js)이 쓰는 도구
  // 이 Mac 사용자의 홈 폴더 아래 경로는 ~ 로 줄여 보인다 (/Users/이름/… 이 어느 한 사람의 경로처럼 보이지 않게)
  const tildeHome = (p) => { const home = window.HF?.home; return p && home && (p === home || p.startsWith(`${home}/`)) ? `~${p.slice(home.length)}` : p || '' }
  window.HF = { h, s, icon: lineIcon, fill, api, toast, changed, block, md, go, ask, keep, handsOn, selecting, bytes, when, preview, tilde: tildeHome, home: null, menuCard, menuTitle, device, openDeviceWindow }
  $('job-new').onclick = async () => { if (await window.HFEdit.editJob(null)) refreshJobs() }

  route()
  setInterval(tick, 2000)
  renderDevices().then(renderDeviceBar)
  setInterval(() => { if (!window.hfPaused) renderDevices().then(renderDeviceBar) }, 5000)
  window.hfWake = () => { tick(); renderDevices().then(renderDeviceBar) }
  // 새 버전이 있으면 사이드바 아래 버전 옆에 [업데이트] (설정 → 업데이트로)
  const updDot = async () => { try { const u = await api('/api/update', null, { local: true }); $('upd').hidden = !u.newer; $('upd').title = u.newer ? `새 버전 ${u.latest}` : '' } catch { /* 그대로 */ } }
  updDot()
  setInterval(updDot, 60000)
}
