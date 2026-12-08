// Job 편집 창과 워크플로우 그래프 편집기.
// - Job: 화면에서 만들고 고친다 (/api/job/save → jobs/<id>.toml). 이름·폴더·지시문·부를 세션·세션이 없을 때 모델·effort·확인 명령·도구·시간 제한·다시 시도·결과물·예약.
// - 워크플로우: 왼쪽 Job 목록에서 판으로 끌어다 놓으면 단계 상자가 생기고, 상자 오른쪽 점을 끌어 다음 상자에 놓으면
//   순서 선(needs)이 생긴다. 선으로 이어지지 않은 상자는 동시에 돈다. [승인] 상자는 사람이 승인해야 다음으로.
//   저장하면 flows/<id>.toml 에 상자 자리(pos)까지 적는다. 선은 "앞 단계가 성공하면" 하나뿐이다.
// app.js 의 HF(h, s, api, toast, ask, go) 를 부를 때 쓴다 (이 파일이 먼저 읽힌다).
window.HFEdit = (() => {
  const HF = () => window.HF
  const MODELS = [['', '기본값'], ['opus', 'Opus'], ['sonnet', 'Sonnet'], ['haiku', 'Haiku'], ['fable', 'Fable']]
  const EFFORTS = ['low', 'medium', 'high', 'xhigh', 'max']
  const lastDir = (p) => String(p || '').split('/').filter(Boolean).pop() || ''
  const WHEN = [['success', '성공하면'], ['failure', '실패하면'], ['always', '끝나면']]
  const splitList = (t) => String(t || '').split(/[,\n]/).map((x) => x.trim()).filter(Boolean)
  const homeOf = (folders) => folders.map((f) => f.match(/^\/Users\/[^/]+/)?.[0]).find(Boolean)
  const tilde = (p, home) => (p && home && p.startsWith(home) ? `~${p.slice(home.length)}` : p || '')
  const short = (t, n) => (t && t.length > n ? `${t.slice(0, n)}…` : t || '')

  // ── Job 편집 창 ──
  // id 가 없으면 새 Job. 저장하면 새 id 를 돌려준다 (취소하면 null). 저장하지 못하면 이유를 위에 적고 다시 연다
  async function editJob(id) {
    const { api, ask, toast } = HF()
    let form = { name: '', folder: '', prompt: '', session: '', check: '', tools: [], deny: [], model: '', effort: '', timeout: '', retry: 0, artifacts: [], schedule: '' }
    if (id) {
      try { form = { ...form, ...(await api(`/api/job?id=${encodeURIComponent(id)}`)).form } } catch (e) { toast(e.message); return null }
    }
    let folders = []
    try { folders = await api('/api/folders') } catch { /* 직접 적기 */ }
    const home = homeOf(folders)
    const suggest = folders.map((f) => ({ value: tilde(f, home) }))
    // 부를 세션: 열린 세션과 대화 기록이 남은 최근 세션 (Job 은 Claude Code 로 돌아서 Codex 세션은 뺀다)
    let sessions = []
    try { sessions = (await api('/api/sessions')).filter((x) => x.agent !== 'codex' && x.agent !== 'agy' && x.kind !== 'auto') } catch { /* 목록 없이 */ }
    // 새로 시작할 때 모델·effort: Claude Code 에이전트의 목록 (없으면 기본 목록)
    let claude = null
    try { claude = (await api('/api/agents')).find((a) => a.id === 'claude') } catch { /* 기본 목록 */ }
    const modelOpts = [{ value: '', label: '기본값' }, ...(claude?.models?.length ? claude.models.map((m) => ({ value: m.id, label: m.name })) : MODELS.slice(1).map(([value, label]) => ({ value, label })))]
    const effortOpts = [{ value: '', label: '기본값' }, ...(claude?.efforts?.length ? claude.efforts : EFFORTS).map((e) => ({ value: e, label: e }))]
    // 프리셋으로 채우기: Job 은 Claude Code 로 돌아서 Claude Code 프리셋만
    let presets = []
    try { presets = (await api('/api/presets')).filter((x) => x.agent === 'claude') } catch { /* 없이 */ }
    const sesLabel = (x) => `${short(x.title || x.name || x.sid.slice(0, 8), 44)}${x.cwd ? ` · ${lastDir(x.cwd)}` : ''}`
    const sesOf = (sid) => sessions.find((x) => x.sid === sid)
    // 일할 폴더: 부를 세션을 고르면 비워 둬도 된다 (그 세션의 폴더에서 일함). 새 Job 에 세션이 없으면 추천 폴더를 넣어 둔다
    const folderHint = (sid) => {
      if (!sid) return '~/dev/my-project'
      const x = sesOf(sid)
      return x?.cwd ? `비워 두면 세션 폴더: ${tilde(x.cwd, home)}` : '비워 두면 그 세션의 폴더'
    }
    // 사람이 고치지 않은 폴더 값 (새 Job 의 추천 폴더나 빈칸). 부를 세션을 바꾸면 이 값일 때만 따라 바꾼다
    let autoFolder = form.folder ? null : form.session ? '' : suggest[0]?.value || ''
    let error = ''
    for (;;) {
      const r = await ask({
        title: id ? `Job 고치기: ${form.name}` : '새 Job',
        wide: true,
        ok: '저장',
        body: `${error ? `저장하지 못했어요: ${error}\n\n` : ''}Job 은 Claude 에게 맡길 일 하나예요. 지시문대로 일하고, 확인 명령을 적으면 그 명령이 성공해야 성공으로 봐요. 허용 도구에 적은 도구만 묻지 않고 써요 (비우면 도구 없이 답만 해요). 워크플로우에서는 단계마다 부를 세션·폴더·모델·effort 를 따로 정할 수 있어요.`,
        fields: [
          { label: '이름', value: form.name, placeholder: '예: 테스트 고치기' },
          { label: '지시문 (Claude 에게 할 말)', value: form.prompt, multiline: true, rows: 6, placeholder: '예: npm test 를 돌려 실패하는 테스트를 고쳐 줘. 고친 내용을 out/fix.md 에 정리해 줘.' },
          {
            label: '부를 세션 (선택)',
            value: form.session || '',
            options: [
              { value: '', label: '부르지 않음 (새로 시작)' },
              ...(form.session && !sesOf(form.session) ? [{ value: form.session, label: `세션 ${form.session.slice(0, 8)} (목록에 없음)` }] : []),
              ...sessions.filter((x) => x.live).map((x) => ({ value: x.sid, label: sesLabel(x), group: '열린 세션' })),
              ...sessions.filter((x) => !x.live).map((x) => ({ value: x.sid, label: sesLabel(x), group: '최근 세션' })),
            ],
            note: '고르면 그 세션의 대화를 복사해 이어서 일해요. 그 세션이 알고 있는 내용과 쓰던 모델 그대로, 그 세션의 폴더에서요. 원래 세션은 건드리지 않아요. 세션이 끝났어도 대화 기록이 남아 있으면 돼요.',
            onchange: (v, f) => {
              const cur = String(f.value(4) || '').trim()
              // 폴더를 아직 안 고쳤으면: 세션을 고르면 비우고(세션 폴더를 따름), 세션을 빼면 추천 폴더로
              if (autoFolder !== null && (cur === autoFolder || !cur)) { autoFolder = v ? '' : suggest[0]?.value || ''; f.set(4, autoFolder) }
              const inp = f.el(4)
              if (inp) inp.placeholder = folderHint(v)
            },
          },
          {
            label: '프리셋으로 채우기 (선택)', value: '',
            options: [{ value: '', label: presets.length ? '고르지 않음' : '고르지 않음 (프리셋은 Sessions 의 [프리셋] 에서 만들어요)' }, ...presets.map((x) => ({ value: x.id, label: x.name }))],
            note: '고르면 아래 모델·effort·허용 도구·막을 도구를 그 프리셋 값으로 채워요. 채운 뒤 고쳐도 되고, 이 칸은 저장하지 않아요 (Claude Code 프리셋만).',
            onchange: (v, f) => {
              const x = presets.find((p) => p.id === v)
              if (!x) return
              f.set(5, x.model || ''); f.set(6, x.effort || '')
              f.set(8, (x.tools || []).join(', ')); f.set(9, (x.deny || []).join(', '))
            },
          },
          {
            label: '세션이 없을 때 일할 폴더', value: form.folder || (id ? '' : autoFolder || ''), placeholder: folderHint(form.session), suggest,
            pick: { label: 'Finder에서 고르기', run: async (cur) => { try { const q = await api('/api/pick-folder', { start: cur || undefined }); return q.path ? tilde(q.path.replace(/\/$/, ''), home) : '' } catch (e) { toast(e.message); return '' } } },
          },
          { label: '세션이 없을 때 모델', options: modelOpts, value: form.model || '' },
          { label: '세션이 없을 때 effort', options: effortOpts, value: form.effort || '', note: '부를 세션을 고르지 않았거나 그 세션의 대화 기록이 없어졌을 때, 이 폴더에서 이 모델·effort 로 새로 시작해요. 부를 세션을 고르고 폴더를 적으면 세션을 불러도 이 폴더에서 일해요.' },
          { label: '성공 확인 명령 (선택)', value: form.check || '', placeholder: '예: npm test' },
          { label: '허용 도구 (쉼표로)', value: (form.tools || []).join(', '), placeholder: '예: Read, Edit, Bash(npm test:*)' },
          { label: '막을 도구 (선택, 쉼표로)', value: (form.deny || []).join(', '), placeholder: '예: Bash(git push:*)' },
          { label: '시간 제한', value: form.timeout || '', placeholder: '20m (90s, 1h 처럼)' },
          { label: '실패하면 다시 해 볼 횟수', value: String(form.retry || 0) },
          { label: '결과물로 모을 파일 (선택, 쉼표로)', value: (form.artifacts || []).join(', '), placeholder: '예: out/report.md, dist/*.png' },
          { label: '예약 (선택)', value: form.schedule || '', placeholder: '예: 매일 09:00 · 평일 09:00 · 30분마다' },
        ],
      })
      if (!r) return null
      const [name, prompt, session, , folder, model, effort, check, tools, deny, timeout, retry, artifacts, schedule] = r
      form = { name, folder, prompt, session, check, model, effort, tools: splitList(tools), deny: splitList(deny), timeout, retry: Math.max(0, parseInt(retry, 10) || 0), artifacts: splitList(artifacts), schedule }
      try {
        const q = await api('/api/job/save', { id: id || undefined, form })
        toast(id ? 'Job 을 고쳤어요' : `Job "${name.trim()}" 을 만들었어요`)
        return q.id
      } catch (e) { error = e.message }
    }
  }

  async function deleteJob(id, name) {
    const { api, ask, toast } = HF()
    if (!(await ask({ title: 'Job 을 지울까요?', body: `"${name || id}" Job 을 지워요. 지난 실행 기록은 남아요.`, ok: '지우기', danger: true }))) return false
    try { await api('/api/job/delete', { id }); toast('Job 을 지웠어요'); return true } catch (e) { toast(e.message); return false }
  }

  // ── 워크플로우 그래프 편집기 ──
  const W = 196 // 상자 너비
  const NH = 64 // 상자 높이
  const GRID = 10
  let ed = null // { id, name, schedule, after:{flow, when}, steps:[{key,id,kind,job,message,needs,context,x,y}], sel, dirty, jobs, flows }
  let el = null // 화면 요소
  let drag = null // 상자 옮기기·선 잇기 중

  const snap = (v) => Math.round(v / GRID) * GRID
  const stepOf = (id) => ed.steps.find((s) => s.id === id)
  const jobName = (jid) => ed.jobs.find((j) => j.id === jid)?.name || jid

  // 같은 Job·승인 칸이 여러 번이면 id 뒤에 -2, -3
  function freshId(base) {
    let id = base
    let n = 2
    while (stepOf(id)) id = `${base}-${n++}`
    return id
  }

  // 자리가 없는 단계: 앞 단계가 없는 것을 왼쪽에, needs 를 따라 오른쪽으로
  function autoLayout(steps) {
    const by = new Map(steps.map((s) => [s.id, s]))
    const depth = new Map()
    const dv = (id, n = 0) => {
      if (depth.has(id)) return depth.get(id)
      const s = by.get(id)
      const v = s && s.needs.length && n <= steps.length ? 1 + Math.max(...s.needs.map((x) => dv(x, n + 1))) : 0
      depth.set(id, v)
      return v
    }
    const rows = []
    for (const s of steps) {
      const d = dv(s.id)
      rows[d] = (rows[d] || 0) + 1
      if (s.x == null) { s.x = 40 + d * (W + 70); s.y = 40 + (rows[d] - 1) * (NH + 40) }
    }
  }

  // from 이 끝나야 to 가 돈다 (to.needs 에 from). 고리가 생기면 false
  function canLink(from, to) {
    if (from === to || stepOf(to).needs.includes(from)) return false
    // to 에서 뒤로 이어진 것들 중에 from 이 있으면 고리
    const seen = new Set()
    const walk = (id) => {
      if (id === from) return true
      if (seen.has(id)) return false
      seen.add(id)
      return ed.steps.filter((s) => s.needs.includes(id)).some((s) => walk(s.id))
    }
    return !walk(to)
  }

  async function loadLists() {
    const { api } = HF()
    try { ed.jobs = (await api('/api/jobs')).jobs.map((x) => x.job) } catch { /* 그대로 */ }
    try { ed.flows = (await api("/api/flows")).flows.map((x) => ({ id: x.flow.id, name: x.flow.name, after: x.flow.after })) } catch { /* 그대로 */ }
    // 단계에서 부를 세션 (Codex 세션은 빼고) 과 새로 시작할 때 고를 모델·effort
    try { ed.sessions = (await api('/api/sessions')).filter((x) => x.agent !== 'codex' && x.agent !== 'agy' && x.kind !== 'auto') } catch { /* 그대로 */ }
    try { ed.claude = (await api('/api/agents')).find((a) => a.id === 'claude') || null } catch { /* 기본 목록 */ }
  }

  // 단계가 어떻게 시작하나: prev(앞 단계 대화 이어받기) · job(Job 설정대로) · call(다른 세션 부르기) · new(세션 없이 새로)
  const startMode = (st) => (st.session === 'none' ? 'new' : st.session ? 'call' : st.context === 'fresh' ? 'job' : 'prev')
  const sesName = (sid) => { const x = (ed.sessions || []).find((s) => s.sid === sid); return x ? short(x.title || x.name || sid.slice(0, 8), 30) : `세션 ${String(sid).slice(0, 8)}` }

  // 편집기 열기: id 가 없으면 새 워크플로우. 같은 것을 다시 열면 저장하지 않은 편집이 남아 있다
  async function openFlow(id) {
    const { api, toast, ask } = HF()
    if (ed && ed.id === (id || null) && el?.root.isConnected) { el.root.hidden = false; return }
    // 다른 워크플로우를 고치던 중이면: 버릴지 묻고, 아니면 그쪽으로 돌아간다
    if (ed?.dirty && !(await ask({ title: '저장하지 않은 고친 내용이 있어요', body: `"${ed.name || '새 워크플로우'}" 의 고친 내용을 버리고 열까요?`, ok: '버리고 열기', danger: true }))) {
      HF().go(ed.id ? `#flowedit-${encodeURIComponent(ed.id)}` : '#flowedit')
      return
    }
    ed = { id: id || null, name: '', schedule: '', after: { flow: '', when: 'success' }, steps: [], sel: null, dirty: false, jobs: [], flows: [], seq: 0 }
    await loadLists()
    if (id) {
      try {
        const f = (await api(`/api/flow?id=${encodeURIComponent(id)}`)).form
        ed.name = f.name || ''
        ed.schedule = f.schedule || ''
        if (f.after) ed.after = { flow: f.after.flow, when: f.after.when || 'success' }
        ed.steps = (f.steps || []).map((s) => ({
          key: ++ed.seq, id: s.id || s.job || 'approve', kind: s.job ? 'job' : 'approve', job: s.job || null,
          message: s.approve || '', needs: s.needs || [], context: s.context || null, x: s.pos?.[0] ?? null, y: s.pos?.[1] ?? null,
          choices: s.choices || [], when: { ...(s.when || {}) },
          session: s.session || null, folder: s.folder || '', model: s.model || '', effort: s.effort || '',
        }))
        autoLayout(ed.steps)
      } catch (e) { toast(e.message) }
    }
    build()
    render()
  }

  function close() {
    if (el) el.root.hidden = true
  }
  const isOpen = () => !!el && !el.root.hidden
  const isDirty = () => !!ed?.dirty

  function touch() {
    ed.dirty = true
    renderTop()
  }

  // ── 화면 뼈대 ──
  function build() {
    const { h } = HF()
    const box = document.getElementById('flow-editor')
    const name = h('input', { id: 'fed-name', class: 'fedname', placeholder: '워크플로우 이름', 'aria-label': '워크플로우 이름', oninput: (e) => { ed.name = e.target.value; touch() } })
    const sched = h('input', { id: 'fed-sched', placeholder: '예약 (선택): 매일 09:00', 'aria-label': '예약', oninput: (e) => { ed.schedule = e.target.value; touch() } })
    const afterSel = h('select', { id: 'fed-after', 'aria-label': '이어서 시작할 앞 워크플로우', onchange: (e) => { ed.after.flow = e.target.value; touch(); renderTop() } })
    const whenSel = h('select', { id: 'fed-when', 'aria-label': '앞 워크플로우가 어떻게 끝나면', onchange: (e) => { ed.after.when = e.target.value; touch() } }, WHEN.map(([v, l]) => h('option', { value: v }, l)))
    const state = h('span', { class: 'sub fedstate', 'aria-live': 'polite' })
    const save = h('button', { class: 'btn', type: 'button', onclick: () => saveFlow() }, '저장')
    const run = h('button', { class: 'btn ghost', type: 'button', onclick: () => runFlow() }, '실행')
    const del = h('button', { class: 'btn quiet danger-text', type: 'button', onclick: () => deleteFlow() }, '지우기')
    const shut = h('button', { class: 'btn quiet', type: 'button', onclick: async () => {
      if (ed.dirty && !(await HF().ask({ title: '저장하지 않고 닫을까요?', body: '고친 내용이 저장되지 않았어요. 닫으면 버려요.', ok: '버리고 닫기', danger: true }))) return
      ed = null
      HF().go('#flows')
    } }, '닫기')
    const top = h('div', { class: 'fedtop' },
      h('div', { class: 'fedrow' }, name, state, h('span', { class: 'fedgrow' }), save, run, del, shut),
      h('div', { class: 'fedrow sub' },
        h('label', { class: 'fedf', for: 'fed-sched' }, '예약', sched),
        h('label', { class: 'fedf', for: 'fed-after' }, '이어서 시작', afterSel, whenSel)))
    // 왼쪽: Job 목록 (끌어다 놓기, 눌러서 넣기)
    const q = h('input', { type: 'search', class: 'fedq', placeholder: 'Job 찾기', 'aria-label': 'Job 찾기', oninput: () => renderPalette() })
    const items = h('div', { class: 'fedjobs', role: 'list' })
    const palette = h('aside', { class: 'fedpal', 'aria-label': '단계로 넣을 것' },
      h('p', { class: 'fedhint' }, '끌어다 판에 놓거나 눌러서 넣어요'),
      h('button', { class: 'fedjob approve', type: 'button', title: '사람이 승인해야 다음 단계로',
        onpointerdown: (e) => startPaletteDrag(e, { approve: true }, '승인 칸'),
        onclick: () => { if (!dropped()) addStep({ approve: true }) } }, h('b', {}, '승인 칸'), h('span', {}, '사람이 확인하고 넘김')),
      q, items,
      h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { const id = await editJob(null); if (id) { await loadLists(); renderPalette() } } }, '+ 새 Job'))
    // 가운데: 판
    const svg = HF().s('svg', { class: 'fededges', 'aria-hidden': 'true' })
    const canvas = h('div', { class: 'fedcanvas', tabindex: '0', role: 'application', 'aria-label': '워크플로우 판. 상자를 끌어 옮기고, 오른쪽 점을 끌어 다음 상자에 놓으면 이어져요. 빈 곳을 끌면 판이 움직이고, 우클릭하면 메뉴가 나와요. 고른 것은 Delete 키로 지워요.',
      onpointerdown: (e) => { if (e.target === canvas || e.target === svg) startPan(e) },
      oncontextmenu: (e) => { if (e.target === canvas || e.target === svg) canvasMenu(e) },
      onkeydown: (e) => { if ((e.key === 'Delete' || e.key === 'Backspace') && ed.sel && e.target === canvas) { e.preventDefault(); removeSel() } } }, svg)
    const wrap = h('div', { class: 'fedwrap' }, canvas)
    // 오른쪽: 고른 것 설정
    const insp = h('aside', { class: 'fedinsp', 'aria-label': '고른 단계 설정' })
    const body = h('div', { class: 'fedbody' }, palette, wrap, insp)
    const root = h('div', { class: 'fed' }, top, body)
    box.replaceChildren(root)
    box.hidden = false
    el = { root: box, name, sched, afterSel, whenSel, state, del, items, q, canvas, wrap, svg, insp }
  }

  // ── 그리기 ──
  function render() {
    renderTop()
    renderPalette()
    renderCanvas()
    renderInspector()
  }

  function renderTop() {
    const { h } = HF()
    if (document.activeElement !== el.name) el.name.value = ed.name
    if (document.activeElement !== el.sched) el.sched.value = ed.schedule
    const others = ed.flows.filter((f) => f.id !== ed.id)
    const want = ed.after.flow
    if (el.afterSel.dataset.sig !== JSON.stringify([others, want])) {
      el.afterSel.dataset.sig = JSON.stringify([others, want])
      el.afterSel.replaceChildren(h('option', { value: '' }, '없음 (직접·예약으로만)'), ...others.map((f) => h('option', { value: f.id, selected: f.id === want || null }, `${f.name} 다음에`)))
      el.afterSel.value = want
    }
    el.whenSel.value = ed.after.when || 'success'
    el.whenSel.hidden = !ed.after.flow
    el.state.textContent = ed.dirty ? '저장 안 함' : ed.id ? '저장됨' : '새 워크플로우'
    el.del.hidden = !ed.id
  }

  function renderPalette() {
    const { h } = HF()
    const words = el.q.value.toLowerCase().split(/\s+/).filter(Boolean)
    const list = ed.jobs.filter((j) => words.every((w) => `${j.name} ${j.id} ${j.folder}`.toLowerCase().includes(w)))
    el.items.replaceChildren(...(list.length ? list.map((j) => h('button', {
      class: 'fedjob', type: 'button', role: 'listitem', title: `${j.name}\n${j.folder}\n\n${short(j.prompt, 200)}`,
      onpointerdown: (e) => startPaletteDrag(e, { job: j.id }, j.name),
      onclick: () => { if (!dropped()) addStep({ job: j.id }) },
    }, h('b', {}, j.name), h('span', {}, j.id))) : [h('p', { class: 'sub' }, ed.jobs.length ? '찾는 Job 이 없어요' : 'Job 이 없어요. [+ 새 Job] 으로 만들어요')]))
  }

  function renderCanvas() {
    const { h, s } = HF()
    const maxX = Math.max(800, ...ed.steps.map((x) => x.x + W + 240))
    const maxY = Math.max(460, ...ed.steps.map((x) => x.y + NH + 160))
    Object.assign(el.canvas.style, { width: `${maxX}px`, height: `${maxY}px` })
    el.svg.setAttribute('width', maxX)
    el.svg.setAttribute('height', maxY)
    // 선: 앞 상자 오른쪽 → 뒤 상자 왼쪽
    const edges = []
    for (const st of ed.steps) {
      for (const n of st.needs) {
        const a = stepOf(n)
        if (!a) continue
        const on = ed.sel?.type === 'edge' && ed.sel.from === n && ed.sel.to === st.id
        const d = curve(a.x + W, a.y + NH / 2, st.x, st.y + NH / 2)
        const cond = st.when?.[n] || 'success'
        const pick = (e) => { e.stopPropagation(); ed.sel = { type: 'edge', from: n, to: st.id }; render(); el.canvas.focus() }
        const mx = (a.x + W + st.x) / 2, my = (a.y + NH / 2 + st.y + NH / 2) / 2
        edges.push(s('g', { class: `fedge c-${condKind(cond)}${on ? ' on' : ''}` },
          s('path', { d, class: 'line', 'marker-end': 'url(#fed-arrow)' }),
          s('path', { d, class: 'hit', onpointerdown: pick, oncontextmenu: (e) => edgeMenu(e, n, st.id) }),
          cond !== 'success' ? s('text', { x: mx, y: my - 6, class: 'fedlabel', 'text-anchor': 'middle', onpointerdown: pick, oncontextmenu: (e) => edgeMenu(e, n, st.id) }, condLabel(cond, a)) : null))
      }
    }
    if (drag?.type === 'link') edges.push(s('path', { d: curve(drag.x1, drag.y1, drag.x2, drag.y2), class: 'fedtmp' }))
    el.svg.replaceChildren(
      s('defs', {}, s('marker', { id: 'fed-arrow', viewBox: '0 0 10 10', refX: 9, refY: 5, markerWidth: 7, markerHeight: 7, orient: 'auto-start-reverse' }, s('path', { d: 'M0 0 L10 5 L0 10 Z', fill: '#8d9299' }))),
      ...edges)
    // 상자
    for (const old of el.canvas.querySelectorAll('.fednode')) old.remove()
    for (const st of ed.steps) {
      const on = ed.sel?.type === 'node' && ed.sel.id === st.id
      const title = st.kind === 'approve' ? '승인' : jobName(st.job)
      const how = { prev: '', job: ' · Job 설정', call: ` · ${st.session ? sesName(st.session) : '세션'} 부름`, new: ' · 새로' }[startMode(st)]
      const sub = st.kind === 'approve' ? (st.choices?.length ? short(`보기: ${st.choices.join(' · ')}`, 40) : short(st.message || '다음으로 넘어가도 될까요?', 40)) : short(`${st.job}${how}`, 34)
      const node = h('div', {
        class: `fednode ${st.kind}${on ? ' on' : ''}`, style: `left:${st.x}px;top:${st.y}px;width:${W}px;height:${NH}px`,
        tabindex: '0', role: 'button', 'aria-label': `${title} 단계${st.needs.length ? `, 앞 단계 ${st.needs.length}개` : ''}`,
        onpointerdown: (e) => startMove(e, st),
        oncontextmenu: (e) => nodeMenu(e, st),
        onkeydown: (e) => {
          if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); ed.sel = { type: 'node', id: st.id }; render() }
          if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); ed.sel = { type: 'node', id: st.id }; removeSel() }
        },
      },
      h('span', { class: 'fedport in', 'aria-hidden': 'true' }),
      h('b', {}, title), h('span', { class: 'sub' }, sub),
      h('span', { class: 'fedport out', title: '끌어서 다음 단계에 놓으면 이어져요', onpointerdown: (e) => startLink(e, st) }))
      el.canvas.append(node)
    }
    if (!ed.steps.length) {
      el.canvas.append(h('p', { class: 'fednode fedempty' }, '왼쪽에서 Job 을 끌어다 여기에 놓아요'))
    }
  }

  // 선 조건: 글자와 색 종류
  const condKind = (c) => (c === 'success' ? 'ok' : c === 'failure' ? 'fail' : c === 'always' ? 'always' : 'choice')
  const condLabel = (c, from) => (c === 'failure' ? (from?.kind === 'approve' ? '거절하면' : '실패하면') : c === 'always' ? '끝나면' : c)

  function curve(x1, y1, x2, y2) {
    const dx = Math.max(40, Math.abs(x2 - x1) / 2)
    return `M${x1} ${y1} C${x1 + dx} ${y1} ${x2 - dx} ${y2} ${x2} ${y2}`
  }

  function renderInspector() {
    const { h } = HF()
    const sel = ed.sel
    if (!sel) {
      el.insp.replaceChildren(h('h3', {}, '설정'), h('p', { class: 'sub' }, '상자나 선을 누르면 여기서 고쳐요.'),
        h('ul', { class: 'fedtips sub' },
          h('li', {}, '선으로 이어진 앞 단계가 성공하면 다음 단계가 돌아요. 선을 누르면 "실패하면"·"끝나면" 갈래로 바꿀 수 있어요.'),
          h('li', {}, '승인 칸에 보기 버튼(예: 배포, 고쳐 줘)을 적으면 사람이 고른 보기에 따라 갈래가 나뉘어요. 고르지 않은 갈래는 건너뛰어요.'),
          h('li', {}, '이어지지 않은 상자들은 동시에 돌아요.'),
          h('li', {}, '왼쪽 Job 을 끌어 판에 놓으면 그 자리에 넣어요. 빈 곳을 끌면 판이 움직여요. 상자·선·빈 곳을 우클릭하면 복제·지우기·조건 바꾸기·승인 칸 넣기가 나와요.'),
          h('li', {}, 'Job 단계는 앞 단계의 대화를 이어받아요. 단계마다 Job 설정대로·다른 세션 부르기·새로 시작으로 바꾸고, 세션이 없을 때 폴더·모델·effort 도 따로 정할 수 있어요.')))
      return
    }
    if (sel.type === 'edge') {
      const a = stepOf(sel.from)
      const b = stepOf(sel.to)
      const nm = (x) => (x.kind === 'approve' ? '승인' : jobName(x.job))
      b.when ||= {}
      const cur = b.when[sel.from] || 'success'
      const opts = a.kind === 'approve' && a.choices?.length
        ? [...a.choices.map((c) => [c, `"${c}" 을(를) 고르면`]), ['always', '무엇을 고르든']]
        : [['success', a.kind === 'approve' ? '승인하면' : '성공하면'], ['failure', a.kind === 'approve' ? '거절하면' : '실패하면'], ['always', '끝나면 (성공·실패 모두)']]
      const condSel = h('select', { id: 'fed-cond', onchange: (e) => { const v = e.target.value; if (v === 'success') delete b.when[sel.from]; else b.when[sel.from] = v; touch(); render() } },
        opts.map(([v, l]) => h('option', { value: v, selected: v === cur }, l)))
      // 보기 이름이 바뀌어 지금 조건이 보기에 없으면 첫 보기로 보이게
      if (!opts.some(([v]) => v === cur)) condSel.value = opts[0][0]
      el.insp.replaceChildren(h('h3', {}, '선 (갈림길 조건)'),
        h('label', { class: 'fedf col', for: 'fed-cond' }, `"${nm(a)}" 이(가) 어떻게 되면 "${nm(b)}" 으로 갈까요?`, condSel),
        h('p', { class: 'sub' }, cur === 'failure' ? '앞 단계가 실패해도 워크플로우는 멈추지 않고 이 갈래로 가요. 성공하면 이 갈래는 건너뛰어요.'
          : cur === 'always' ? '앞 단계가 성공해도 실패해도 이 갈래로 가요.'
          : a.choices?.includes(cur) ? `승인 칸에서 "${cur}" 을(를) 누르면 이 갈래로 가고, 다른 보기를 누르면 건너뛰어요.`
          : '앞 단계가 성공하면 이 갈래로 가요. 실패하면 (실패 갈래가 없으면) 워크플로우가 멈춰요.'),
        h('button', { class: 'btn quiet sm danger-text', type: 'button', onclick: () => removeSel() }, '선 지우기'))
      return
    }
    const st = stepOf(sel.id)
    if (!st) { ed.sel = null; renderInspector(); return }
    const targets = ed.steps.filter((x) => x.id !== st.id && canLink(st.id, x.id))
    const linkSel = h('select', { id: 'fed-link', 'aria-label': '다음 단계로 이을 상자' }, h('option', { value: '' }, '고르기'), targets.map((x) => h('option', { value: x.id }, x.kind === 'approve' ? `승인 (${x.id})` : `${jobName(x.job)} (${x.id})`)))
    const parts = [h('h3', {}, st.kind === 'approve' ? '승인 칸' : jobName(st.job))]
    if (st.kind === 'approve') {
      const ta = h('textarea', { id: 'fed-msg', rows: 3, placeholder: '다음으로 넘어가도 될까요?', oninput: (e) => { st.message = e.target.value; touch(); renderCanvas() } })
      ta.value = st.message || ''
      parts.push(h('label', { class: 'fedf col', for: 'fed-msg' }, '승인할 때 볼 질문', ta))
      // 보기 버튼: 적으면 승인·거절 대신 이 버튼들이 보이고, 선마다 어느 보기일 때 갈지 정한다
      const ch = h('input', { id: 'fed-choices', placeholder: '예: 배포, 고쳐 줘, 그만 (비우면 승인·거절)', value: (st.choices || []).join(', '),
        onchange: (e) => {
          const list = [...new Set(e.target.value.split(',').map((x) => x.trim()).filter(Boolean))].slice(0, 6)
          st.choices = list.length >= 2 ? list : []
          if (list.length === 1) HF().toast('보기는 두 개 이상 적어요')
          // 없어진 보기를 조건으로 쓰던 선은 기본(승인하면·첫 보기)으로
          for (const x of ed.steps) {
            const c = x.when?.[st.id]
            if (c && c !== 'always' && !(st.choices.length ? st.choices.includes(c) : ['success', 'failure'].includes(c))) delete x.when[st.id]
          }
          touch(); render()
        } })
      parts.push(h('label', { class: 'fedf col', for: 'fed-choices' }, '보기 버튼 (쉼표로, 2~6개)', ch),
        h('p', { class: 'sub' }, st.choices?.length ? '이 칸에서 나가는 선을 눌러 어느 보기일 때 갈지 골라요. 아무 선도 없는 보기(예: 그만)를 누르면 거기서 끝나요.' : '비워 두면 승인·거절이에요. 나가는 선을 눌러 "거절하면" 갈래도 만들 수 있어요.'))
    } else {
      const job = ed.jobs.find((j) => j.id === st.job)
      if (!job) parts.push(h('p', { class: 'sub' }, `Job "${st.job}" 이 없어요`))
      if (job) parts.push(h('p', { class: 'fedprompt' }, short(job.prompt, 220)))
      parts.push(...startControls(st, job))
      parts.push(h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { if (await editJob(st.job)) { await loadLists(); render() } } }, 'Job 고치기'))
    }
    parts.push(h('div', { class: 'fedlink' }, h('label', { class: 'fedf col', for: 'fed-link' }, '다음 단계로 잇기', linkSel),
      h('button', { class: 'btn ghost sm', type: 'button', onclick: () => { const to = linkSel.value; if (to) link(st.id, to) } }, '잇기')))
    if (st.needs.length) parts.push(h('p', { class: 'sub' }, `앞 단계: ${st.needs.map((n) => { const x = stepOf(n); return x ? (x.kind === 'approve' ? '승인' : jobName(x.job)) : n }).join(', ')}`))
    parts.push(h('button', { class: 'btn quiet sm danger-text', type: 'button', onclick: () => removeSel() }, '단계 빼기'))
    el.insp.replaceChildren(...parts)
  }

  // Job 단계: 어떻게 시작할지(앞 단계 이어받기·Job 설정대로·다른 세션 부르기·새로)와 세션이 없을 때 폴더·모델·effort.
  // 비워 둔 값은 Job 설정을 따른다 (같은 Job 이라도 워크플로우마다 다르게)
  function startControls(st, job) {
    const { h } = HF()
    const sessions = ed.sessions || []
    const jobHow = job?.session ? `부를 세션: ${sesName(job.session)}` : '새로 시작'
    const mode = startMode(st)
    const set = (patch) => { Object.assign(st, patch); touch(); renderCanvas(); renderInspector() }
    const modeSel = h('select', { id: 'fed-start', 'aria-label': '이 단계를 어떻게 시작할까요', onchange: (e) => {
      const v = e.target.value
      if (v === 'prev') set({ context: null, session: null })
      else if (v === 'job') set({ context: 'fresh', session: null })
      else if (v === 'new') set({ context: null, session: 'none' })
      else set({ context: null, session: st.session && st.session !== 'none' ? st.session : job?.session || sessions[0]?.sid || null })
    } }, [
      ['prev', '앞 단계 대화를 이어받기'],
      ['job', `Job 설정대로 (${jobHow})`],
      ['call', '다른 세션 부르기'],
      ['new', '세션 없이 새로 시작'],
    ].map(([v, l]) => h('option', { value: v, selected: v === mode || null }, l)))
    const out = [h('label', { class: 'fedf col', for: 'fed-start' }, '어떻게 시작할까요', modeSel)]
    if (mode === 'call') {
      const one = (x) => h('option', { value: x.sid, selected: x.sid === st.session || null }, `${short(x.title || x.name || x.sid.slice(0, 8), 34)}${x.cwd ? ` · ${lastDir(x.cwd)}` : ''}`)
      const sesSel = h('select', { id: 'fed-ses', 'aria-label': '부를 세션', onchange: (e) => set({ session: e.target.value || null }) },
        st.session && !sessions.some((x) => x.sid === st.session) ? h('option', { value: st.session, selected: true }, `세션 ${st.session.slice(0, 8)} (목록에 없음)`) : null,
        sessions.some((x) => x.live) ? h('optgroup', { label: '열린 세션' }, sessions.filter((x) => x.live).map(one)) : null,
        sessions.some((x) => !x.live) ? h('optgroup', { label: '최근 세션' }, sessions.filter((x) => !x.live).map(one)) : null)
      out.push(h('label', { class: 'fedf col', for: 'fed-ses' }, '부를 세션', sesSel))
    }
    const hint = {
      prev: '앞 단계의 대화를 복사해 이어 가요. 앞 단계가 없거나 폴더가 다르면 Job 설정대로 시작해요.',
      job: job?.session ? 'Job 에 정한 세션의 대화를 복사해 이어 가요. 그 세션의 대화 기록이 없으면 아래 값으로 새로 시작해요. 앞 단계 결과는 지시문 앞에 붙어요.' : '아래 값(비우면 Job 설정)으로 새로 시작해요. 앞 단계 결과는 지시문 앞에 붙어요.',
      call: '이 단계에서만 이 세션의 대화를 복사해 이어 가요 (원래 세션은 그대로). 대화 기록이 없으면 아래 값으로 새로 시작해요. 앞 단계 결과는 지시문 앞에 붙어요.',
      new: 'Job 에 정한 세션도 부르지 않고 아래 값으로 새로 시작해요. 앞 단계 결과는 지시문 앞에 붙어요.',
    }[mode]
    out.push(h('p', { class: 'sub fedhow' }, hint))
    // 세션이 없을 때 (새로 시작할 때) 값: 비우면 Job 설정
    const models = ed.claude?.models?.length ? ed.claude.models.map((m) => [m.id, m.name]) : MODELS.slice(1)
    const efforts = ed.claude?.efforts?.length ? ed.claude.efforts : EFFORTS
    const nameOfModel = (id) => models.find(([v]) => v === id)?.[1] || id
    const folderIn = h('input', { id: 'fed-folder', value: st.folder || '', placeholder: job ? `Job 설정: ${job.folder ? tilde(job.folder) : '부를 세션의 폴더'}` : '', autocomplete: 'off',
      oninput: (e) => { st.folder = e.target.value; touch() } })
    const modelSel = h('select', { id: 'fed-model', onchange: (e) => { st.model = e.target.value; touch() } },
      h('option', { value: '' }, `Job 설정 (${job?.model ? nameOfModel(job.model) : '기본값'})`),
      models.map(([v, l]) => h('option', { value: v, selected: v === st.model || null }, l)))
    const effortSel = h('select', { id: 'fed-effort', onchange: (e) => { st.effort = e.target.value; touch() } },
      h('option', { value: '' }, `Job 설정 (${job?.effort || '기본값'})`),
      efforts.map((v) => h('option', { value: v, selected: v === st.effort || null }, v)))
    out.push(h('fieldset', { class: 'fedset' }, h('legend', {}, '세션이 없을 때'),
      h('label', { class: 'fedf col', for: 'fed-folder' }, '일할 폴더', folderIn),
      h('label', { class: 'fedf col', for: 'fed-model' }, '모델', modelSel),
      h('label', { class: 'fedf col', for: 'fed-effort' }, 'effort', effortSel)))
    return out
  }

  // ── 편집 ──
  function addStep(what, x, y) {
    const st = what.approve
      ? { key: ++ed.seq, id: freshId('approve'), kind: 'approve', job: null, message: '', needs: [], context: null, choices: [], when: {} }
      : { key: ++ed.seq, id: freshId(what.job), kind: 'job', job: what.job, message: '', needs: [], context: null, session: null, folder: '', model: '', effort: '', choices: [], when: {} }
    if (x == null) {
      // 눌러서 넣으면: 고른 상자 오른쪽(그 다음 단계로 이어서), 없으면 빈 자리
      const prev = ed.sel?.type === 'node' ? stepOf(ed.sel.id) : null
      if (prev) { x = prev.x + W + 70; y = prev.y; st.needs = [prev.id] } else { x = 40; y = 40 + ed.steps.length * (NH + 30) }
    }
    st.x = snap(Math.max(0, x))
    st.y = snap(Math.max(0, y))
    ed.steps.push(st)
    ed.sel = { type: 'node', id: st.id }
    touch()
    render()
  }

  function link(from, to) {
    if (!canLink(from, to)) { HF().toast('이을 수 없어요 (이미 이어졌거나 서로를 기다리게 돼요)'); return }
    stepOf(to).needs.push(from)
    ed.sel = { type: 'edge', from, to }
    touch()
    render()
  }

  function removeSel() {
    const sel = ed.sel
    if (!sel) return
    if (sel.type === 'edge') {
      const to = stepOf(sel.to)
      if (to) { to.needs = to.needs.filter((n) => n !== sel.from); delete to.when?.[sel.from] }
    } else {
      ed.steps = ed.steps.filter((x) => x.id !== sel.id)
      for (const x of ed.steps) { x.needs = x.needs.filter((n) => n !== sel.id); delete x.when?.[sel.id] }
    }
    ed.sel = null
    touch()
    render()
    el.canvas.focus()
  }

  // 상자 옮기기 (끌기). 조금만 움직이면 고르기로 본다
  // ── 끌어서 넣기 (포인터): 왼쪽 목록의 Job·승인 칸을 끌어 판 위에 놓으면 그 자리에 단계가 생긴다 ──
  let dropAt = 0
  const dropped = () => Date.now() - dropAt < 400 // 막 끌어다 놓았으면 뒤따르는 누르기(click)는 넣지 않는다
  function startPaletteDrag(e, what, label) {
    if (e.button !== 0) return
    const start = { x: e.clientX, y: e.clientY }
    let ghost = null
    const over = (ev) => { const r = el.wrap.getBoundingClientRect(); return ev.clientX >= r.left && ev.clientX <= r.right && ev.clientY >= r.top && ev.clientY <= r.bottom }
    const move = (ev) => {
      if (!ghost) {
        if (Math.abs(ev.clientX - start.x) + Math.abs(ev.clientY - start.y) < 6) return
        ghost = HF().h('div', { class: 'fedghost', 'aria-hidden': 'true' }, label)
        document.body.append(ghost)
        document.body.classList.add('fed-dragging')
      }
      ghost.style.left = `${ev.clientX + 12}px`
      ghost.style.top = `${ev.clientY + 10}px`
      el.wrap.classList.toggle('drop', over(ev))
    }
    const up = (ev) => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', cancel)
      if (!ghost) return
      ghost.remove()
      document.body.classList.remove('fed-dragging')
      el.wrap.classList.remove('drop')
      dropAt = Date.now()
      if (ev.type === 'pointerup' && over(ev)) {
        // 판 기준 자리 (판이 스크롤과 함께 움직이므로 판의 화면 위치를 빼면 된다)
        const r = el.canvas.getBoundingClientRect()
        addStep(what, Math.max(0, ev.clientX - r.left - W / 2), Math.max(0, ev.clientY - r.top - NH / 2))
      }
    }
    const cancel = (ev) => up(ev)
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', cancel)
  }

  // 판의 빈 곳을 끌면 판이 따라 움직인다 (넓은 워크플로우). 끌지 않고 누르기만 하면 고른 것을 푼다
  function startPan(e) {
    if (e.button !== 0) return
    const start = { x: e.clientX, y: e.clientY, l: el.wrap.scrollLeft, t: el.wrap.scrollTop }
    let moved = false
    const move = (ev) => {
      const dx = ev.clientX - start.x, dy = ev.clientY - start.y
      if (!moved && Math.abs(dx) + Math.abs(dy) < 4) return
      moved = true
      el.wrap.classList.add('panning')
      el.wrap.scrollLeft = start.l - dx
      el.wrap.scrollTop = start.t - dy
    }
    const up = () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      el.wrap.classList.remove('panning')
      if (!moved && ed.sel) { ed.sel = null; render() }
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
  }

  // ── 우클릭 메뉴 ──
  const menu = (e, label, items) => window.HFViews?.menu?.(e, label, items)
  function nodeMenu(e, st) {
    e.stopPropagation()
    ed.sel = { type: 'node', id: st.id }
    render()
    const name = st.kind === 'approve' ? '승인 칸' : jobName(st.job)
    const items = [['설정 보기', () => { ed.sel = { type: 'node', id: st.id }; render(); el.insp.querySelector('input, select, textarea')?.focus() }]]
    if (st.kind === 'job') items.push(['Job 고치기', async () => { if (await editJob(st.job)) { await loadLists(); render() } }])
    items.push(['복제', () => duplicate(st)], null, ['단계 빼기', () => { ed.sel = { type: 'node', id: st.id }; removeSel() }, { danger: true }])
    menu(e, name, items)
  }
  function edgeMenu(e, from, to) {
    e.preventDefault()
    e.stopPropagation()
    const a = stepOf(from), b = stepOf(to)
    if (!a || !b) return
    ed.sel = { type: 'edge', from, to }
    render()
    b.when ||= {}
    const cur = b.when[from] || 'success'
    const set = (v) => () => { if (v === 'success') delete b.when[from]; else b.when[from] = v; touch(); render() }
    const opts = a.kind === 'approve' && a.choices?.length
      ? [...a.choices.map((c) => [`"${c}" 을(를) 고르면`, c]), ['무엇을 고르든', 'always']]
      : [[a.kind === 'approve' ? '승인하면' : '성공하면', 'success'], [a.kind === 'approve' ? '거절하면' : '실패하면', 'failure'], ['끝나면 (성공·실패 모두)', 'always']]
    menu(e, '선', [...opts.map(([l, v]) => [l, set(v), { on: v === cur }]), null, ['선 지우기', () => { ed.sel = { type: 'edge', from, to }; removeSel() }, { danger: true }]])
  }
  function canvasMenu(e) {
    const r = el.canvas.getBoundingClientRect()
    const x = Math.max(0, e.clientX - r.left - W / 2), y = Math.max(0, e.clientY - r.top - NH / 2)
    menu(e, '판', [
      ['여기에 승인 칸 넣기', () => addStep({ approve: true }, x, y)],
      ed.steps.length ? ['상자 자동 정렬', () => { for (const s of ed.steps) { s.x = null; s.y = null } autoLayout(ed.steps); touch(); render() }] : null,
    ].filter(Boolean))
  }
  // 같은 설정의 단계를 하나 더 (앞 단계·조건도 같게, 오른쪽 아래에)
  function duplicate(st) {
    const copy = { ...st, key: ++ed.seq, id: freshId(st.kind === 'approve' ? 'approve' : st.job), needs: [...st.needs], when: { ...(st.when || {}) }, choices: [...(st.choices || [])], x: snap(st.x + 30), y: snap(st.y + NH + 30) }
    ed.steps.push(copy)
    ed.sel = { type: 'node', id: copy.id }
    touch()
    render()
  }

  function startMove(e, st) {
    if (e.button !== 0 || e.target.closest('.fedport.out')) return
    e.preventDefault()
    const node = e.currentTarget
    node.setPointerCapture(e.pointerId)
    const start = { x: e.clientX, y: e.clientY, sx: st.x, sy: st.y }
    let moved = false
    const move = (ev) => {
      const dx = ev.clientX - start.x
      const dy = ev.clientY - start.y
      if (!moved && Math.abs(dx) + Math.abs(dy) < 4) return
      moved = true
      st.x = snap(Math.max(0, start.sx + dx))
      st.y = snap(Math.max(0, start.sy + dy))
      node.style.left = `${st.x}px`
      node.style.top = `${st.y}px`
      renderCanvasEdgesOnly()
    }
    const up = () => {
      node.removeEventListener('pointermove', move)
      node.removeEventListener('pointerup', up)
      node.removeEventListener('pointercancel', up)
      ed.sel = { type: 'node', id: st.id }
      if (moved) touch()
      render()
      el.canvas.querySelector('.fednode.on')?.focus()
    }
    node.addEventListener('pointermove', move)
    node.addEventListener('pointerup', up)
    node.addEventListener('pointercancel', up)
  }

  // 선 잇기: 오른쪽 점을 끌어 다음 상자 위에서 놓는다
  function startLink(e, st) {
    if (e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
    const port = e.currentTarget
    port.setPointerCapture(e.pointerId)
    const r = el.canvas.getBoundingClientRect()
    const at = (ev) => ({ x: ev.clientX - r.left, y: ev.clientY - r.top })
    drag = { type: 'link', from: st.id, x1: st.x + W, y1: st.y + NH / 2, x2: st.x + W, y2: st.y + NH / 2 }
    const move = (ev) => { const p = at(ev); drag.x2 = p.x; drag.y2 = p.y; renderCanvasEdgesOnly() }
    const up = (ev) => {
      port.removeEventListener('pointermove', move)
      port.removeEventListener('pointerup', up)
      port.removeEventListener('pointercancel', up)
      const p = at(ev)
      drag = null
      const to = ed.steps.find((x) => x.id !== st.id && p.x >= x.x && p.x <= x.x + W && p.y >= x.y && p.y <= x.y + NH)
      if (to) link(st.id, to.id)
      else render()
    }
    port.addEventListener('pointermove', move)
    port.addEventListener('pointerup', up)
    port.addEventListener('pointercancel', up)
  }

  // 끄는 동안에는 선만 다시 그린다 (상자를 다시 만들면 끌던 것이 끊긴다)
  function renderCanvasEdgesOnly() {
    const { s } = HF()
    const defs = el.svg.querySelector('defs')
    const edges = []
    for (const st of ed.steps) for (const n of st.needs) {
      const a = stepOf(n)
      if (a) edges.push(s('path', { d: curve(a.x + W, a.y + NH / 2, st.x, st.y + NH / 2), class: 'fedge-line', 'marker-end': 'url(#fed-arrow)' }))
    }
    if (drag?.type === 'link') edges.push(s('path', { d: curve(drag.x1, drag.y1, drag.x2, drag.y2), class: 'fedtmp' }))
    el.svg.replaceChildren(defs, ...edges)
  }

  // ── 저장·실행·지우기 ──
  function formOf() {
    return {
      name: ed.name,
      schedule: ed.schedule || null,
      after: ed.after.flow ? { flow: ed.after.flow, when: ed.after.when || 'success' } : null,
      steps: ed.steps.map((s) => ({
        id: s.id, job: s.kind === 'job' ? s.job : null, approve: s.kind === 'approve' ? s.message || '' : null,
        needs: s.needs, context: s.context || null, pos: [Math.round(s.x), Math.round(s.y)],
        choices: s.kind === 'approve' ? s.choices || [] : [],
        when: Object.fromEntries(Object.entries(s.when || {}).filter(([k, v]) => s.needs.includes(k) && v && v !== 'success')),
        ...(s.kind === 'job' ? { session: s.session || null, folder: (s.folder || '').trim() || null, model: s.model || null, effort: s.effort || null } : {}),
      })),
    }
  }

  async function saveFlow() {
    const { api, toast } = HF()
    try {
      const q = await api('/api/flow/save', { id: ed.id || undefined, form: formOf() })
      const wasNew = !ed.id
      ed.id = q.id
      ed.dirty = false
      await loadLists()
      render()
      toast(wasNew ? '워크플로우를 만들었어요' : '저장했어요')
      if (wasNew) history.replaceState(null, '', `#flowedit-${encodeURIComponent(q.id)}`)
      return true
    } catch (e) { toast(`저장하지 못했어요: ${e.message}`); return false }
  }

  async function runFlow() {
    const { api, toast, ask, go } = HF()
    if (ed.dirty || !ed.id) {
      if (!(await ask({ title: '저장하고 실행할까요?', body: '저장하지 않은 고친 내용이 있어요. 저장한 뒤 실행해요.', ok: '저장하고 실행' }))) return
      if (!(await saveFlow())) return
    }
    try { const { id } = await api('/api/flow-run', { flow: ed.id }); go(`#flow-${id}`) } catch (e) { toast(e.message) }
  }

  // 워크플로우 지우기 (목록의 [지우기] 와 편집기의 [지우기]). next: 이 워크플로우가 끝나면 이어서 시작하는 것들 [{name}]
  async function removeFlow(id, name, next = []) {
    const { api, ask, toast } = HF()
    if (next.length) {
      await ask({ title: '아직 지울 수 없어요', body: `"${next.map((d) => d.name).join('", "')}" 이(가) 이 워크플로우가 끝나면 이어서 시작해요. 그 워크플로우를 열어 [이어서 시작] 을 먼저 풀어 주세요.`, ok: '확인' })
      return false
    }
    if (!(await ask({ title: '워크플로우를 지울까요?', body: `"${name || id}" 워크플로우를 지워요. 단계로 쓰던 Job 과 지난 실행 기록은 남아요.`, ok: '지우기', danger: true }))) return false
    try {
      await api('/api/flow/delete', { id })
      toast('워크플로우를 지웠어요')
      return true
    } catch (e) { toast(e.message); return false }
  }

  async function deleteFlow() {
    if (!ed.id) return
    const next = (ed.flows || []).filter((f) => f.after?.flow === ed.id).map((f) => ({ name: f.name }))
    if (!(await removeFlow(ed.id, ed.name, next))) return
    ed = null
    HF().go('#flows')
  }

  return { editJob, deleteJob, removeFlow, openFlow, close, isOpen, isDirty }
})()
