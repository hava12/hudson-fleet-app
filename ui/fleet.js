// 현황·PARA 화면 (기존 hudson-fleet 에서 옮김). app.js 가 만든 window.HF 도구(h, api, toast …)를 부를 때 쓴다.
// 서버에서 온 값은 모두 글자로만 넣는다 (textContent).
window.HFViews = (() => {
  const G = { work: '작업 중', wait: '입력 대기', idle: '쉬는 중' }
  const grp = (s) => (['busy', 'running'].includes(s) ? 'work' : ['blocked', 'waiting', 'needs_input'].includes(s) ? 'wait' : 'idle')
  const DEAD = ['stopped', 'completed', 'done', 'failed']
  const TASK = { todo: '남은 일', done: '완료', stopped: '중단', rejected: '반려' }
  const TAGS = ['개발', '디자인', '기획', '테스트', '문서', '디버그', '데이터', '운영', '기타']
  const PST = { pending: '시작 전', active: '진행 중', done: '끝남' }
  const store = {
    get: (k, d) => { try { return localStorage.getItem(k) ?? d } catch { return d } },
    set: (k, v) => { try { localStorage.setItem(k, v) } catch {} },
  }
  const tilde = (p, home) => (p && home && p.startsWith(home) ? `~${p.slice(home.length)}` : p || '')
  const modelName = (m) => (m ? m.replace(/^claude-/, '').replace(/-(\d+)-(\d+).*$/, ' $1.$2').replace(/^./, (c) => c.toUpperCase()) : '')
  const tok = (n) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}K` : String(n))
  const short = (t, n) => (t && t.length > n ? `${t.slice(0, n)}…` : t || '')
  const $ = (id) => document.getElementById(id)

  const st = { graph: null, panel: null, projects: [], todoProject: store.get('todoproj', ''), asg: {}, asgList: [], asgSig: '' }
  const isLive = (sid) => !!st.graph?.nodes.some((n) => n.type === 'session' && n.sessionId === sid && !DEAD.includes(n.status))
  const liveSessions = () => (st.graph?.nodes || []).filter((n) => n.type === 'session' && !DEAD.includes(n.status) && n.kind !== 'auto')

  async function loadProjects() {
    try { st.projects = await HF.api('/api/projects') } catch { /* 그대로 */ }
  }

  function gpill(g) {
    return HF.h('span', { class: `pill g-${g}` }, HF.h('span', { class: 'pdot', 'aria-hidden': 'true' }), G[g])
  }

  // 흐름도 (작업을 끝낼 때 에이전트가 남긴 그림): 시작 → 단계 → 결과
  function flowView(f) {
    const { h } = HF
    return h('ol', { class: 'tflow' },
      f.trigger ? h('li', { class: 'ftrig' }, h('b', {}, '시작 '), f.trigger) : null,
      (f.steps || []).map((s) => h('li', {}, h('b', {}, s.title), s.detail ? ` ${s.detail}` : '', s.branch ? h('span', { class: 'sub' }, ` (${s.branch})`) : null)),
      (f.outputs || []).length ? h('li', { class: 'fout' }, h('b', {}, '결과 '), f.outputs.join(', ')) : null)
  }

  // 작업 한 줄: edit 이 'status' 면 분류·프로젝트, 'all' 이면 종류·지우기까지, false 면 읽기만
  function taskRow(t, { edit = 'status', lead = null, onChange } = {}) {
    const { h } = HF
    const upd = async (patch) => {
      try { await HF.api('/api/task', { id: t.id, ...patch }); onChange?.() } catch (e) { HF.toast(e.message) }
    }
    let details = []
    let flow = null
    try { details = JSON.parse(t.details || '[]') } catch { /* 빈 것으로 */ }
    try { flow = t.flow ? JSON.parse(t.flow) : null } catch { /* 없음 */ }
    const extra = details.length || (t.note && t.status !== 'todo') || flow || t.brief
    const status = edit
      ? h('select', { 'aria-label': '분류', onchange: (e) => upd({ status: e.target.value }) }, Object.entries(TASK).map(([k, v]) => h('option', { value: k, selected: k === t.status }, v)))
      : h('span', { class: 'pill' }, TASK[t.status] || t.status)
    const projects = edit && st.projects.length
      ? h('select', { 'aria-label': '프로젝트', onchange: (e) => upd({ project: Number(e.target.value) }) },
          h('option', { value: 0 }, '프로젝트 없음'),
          st.projects.filter((p) => p.status !== 'done' || p.id === t.project_id).map((p) => h('option', { value: p.id, selected: p.id === t.project_id }, p.name)))
      : null
    return h('div', { class: `trow s-${t.status}` },
      lead,
      h('div', { class: 'grow' },
        h('span', { class: 'ttext' }, t.text),
        h('span', { class: 'sub' }, `  #${t.id}${t.tag ? `, ${t.tag}` : ''}`),
        extra ? h('details', { class: 'tmore', 'data-k': `task-${t.id}` }, h('summary', {}, '자세히'),
          details.length ? h('ul', {}, details.map((d) => h('li', {}, d))) : null,
          t.brief ? h('div', { class: 'bbrief' }, HF.md(t.brief)) : null,
          t.note && t.status !== 'todo' ? h('p', { class: 'sub' }, `결과: ${t.note}`) : null,
          flow ? flowView(flow) : null) : null),
      status,
      edit === 'all' ? h('select', { 'aria-label': '종류', onchange: (e) => upd({ tag: e.target.value }) }, TAGS.map((x) => h('option', { value: x, selected: x === t.tag }, x))) : null,
      projects,
      assignCtl(t, edit),
      edit === 'all' ? h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { if (await HF.ask({ title: '이 작업 기록을 지울까요?', body: t.text, ok: '지우기', danger: true })) upd({ delete: true }) } }, '지우기') : null)
  }

  // ── 남은 일 맡기기 ──
  // 남은 일(할 일·중단)을 Claude 에게 넘겨 뒤에서 돌리고, 끝나면 확인 대기로 받아 승인·돌려보내기·그만두기.

  const ASTATE = { running: '도는 중', review: '확인 대기', done: '승인함', cancelled: '그만둠' }
  // 맡긴 일이 마지막 답의 "정할 것:" 에 남긴 질문들 (있으면 확인 대기가 "답이 필요해요")
  const asgQs = (a) => { const q = a?.questions; if (Array.isArray(q)) return q; try { return q ? JSON.parse(q) : [] } catch { return [] } }
  const asgText = (a) => (a.state === 'review' ? (asgQs(a).length ? '답이 필요해요' : '확인 대기') : '맡김: 도는 중')
  const apill = (state, ask) => HF.h('span', { class: `pill asg-${state}${ask ? ' asg-ask' : ''}` }, HF.h('span', { class: 'pdot', 'aria-hidden': 'true' }), ask && state === 'review' ? '답이 필요해요' : ASTATE[state] || state)

  function assignCtl(t, edit) {
    const { h } = HF
    const a = st.asg[t.id]
    if (a) return h('a', { class: `pill asg-${a.state}${asgQs(a).length ? ' asg-ask' : ''}`, href: `#assign-${a.id}`, title: '맡긴 일 보기' }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), asgText(a))
    if (edit !== false && (t.status === 'todo' || t.status === 'stopped')) return h('button', { class: 'btn ghost sm', type: 'button', onclick: () => assignTask(t) }, '맡기기')
    return null
  }

  // 도는 중·확인 대기인 맡긴 일. 바뀌었으면 true (작업 줄을 다시 그린다)
  async function loadAssignments() {
    let list
    try { list = await HF.api('/api/assignments') } catch { return false }
    const sig = JSON.stringify(list.map((a) => [a.id, a.state, a.updated_at, a.run_status]))
    st.asgList = list
    st.asg = Object.fromEntries(list.map((a) => [a.task_id, a]))
    if (sig === st.asgSig) return false
    st.asgSig = sig
    for (const k of ['todo', 'panel', 'para', 'board']) HF.changed(k, null)
    return true
  }

  // stay: 칸반처럼 지금 화면에 머무를 때 (맡긴 일 화면으로 옮기지 않는다). 맡겼으면 true
  async function assignTask(t, { stay = false } = {}) {
    let pv
    try { pv = await HF.api(`/api/assign/preview?task_id=${t.id}`) } catch (e) { HF.toast(e.message); return false }
    if (pv.active) { if (stay) HF.toast('이미 맡긴 일이에요'); else location.hash = `#assign-${pv.active}`; return false }
    const home = st.graph?.home
    const opt = (k, label) => {
      const p = pv[k]
      if (!p.ok) return { value: k, label: `${label}: 할 수 없음 (${p.error})`, disabled: true }
      const fallback = k === 'continue' && p.mode !== 'continue' ? ' (대화를 찾지 못해 새로 시작)' : ''
      return { value: k, label: `${label}${fallback}, ${tilde(p.folder, home)}` }
    }
    const modes = [opt('continue', pv.session ? `"${short(pv.session, 24)}" 세션 이어서` : '그 일을 남긴 세션 이어서'), opt('fresh', '새로 시작')]
    const first = modes.find((m) => !m.disabled)
    if (!first) { HF.toast(pv.fresh.error || '맡길 수 없어요'); return false }
    const r = await HF.ask({
      title: '이 일을 Claude 에게 맡길까요?',
      body: `#${t.id} ${t.text}\n뒤에서 돌고, 끝나면 "나를 기다리는 일"에 확인 대기로 올라와요.${(pv.continue.copy || pv.fresh.copy) ? '\n고치기는 프로젝트 복사본에서 해요. 원래 폴더는 승인할 때만 바뀌고, 같은 폴더의 다른 세션 작업과 섞이지 않아요.' : ''}\n명령은 샌드박스 안에서 돌아요: 조사는 어디에도 쓰지 못하고, 고치기는 복사본(과 빌드 캐시)에만 써요. 열쇠·토큰 폴더는 읽지 못하고, 네트워크는 패키지 저장소만 돼요.\n커밋·push 는 막아 두니, 바뀐 내용을 보고 승인한 뒤 직접 커밋하세요.`,
      ok: '맡기기',
      fields: [
        { label: '어떻게', options: modes, value: first.value },
        { label: '권한', options: [{ value: 'edit', label: '고치기: 파일 수정과 명령 실행' }, { value: 'read', label: '조사만: 파일을 바꾸지 않음' }], value: 'edit' },
      ],
    })
    if (!r) return false
    try {
      const a = await HF.api('/api/assign', { task_id: t.id, mode: r[0], power: r[1] })
      HF.toast(a.note || '맡겼어요. 끝나면 알려 드려요')
      await loadAssignments()
      if (!stay) location.hash = `#assign-${a.id}`
      else { HF.changed('board', null); HF.go(`#task-${t.id}`) }
      return true
    } catch (e) { HF.toast(e.message); return false }
  }

  const ast = { id: null, detail: null, scrolled: null }

  async function refreshAssign(selId) {
    const { h } = HF
    const box = document.getElementById('assign-box')
    if (!box) return
    if (ast.id !== selId) { ast.id = selId; ast.detail = null }
    if (selId) {
      const inList = st.asgList.find((a) => a.id === selId)
      const stale = !ast.detail || ast.detail.state === 'running' || (inList && inList.updated_at !== ast.detail.updated_at)
      if (stale) { try { ast.detail = await HF.api(`/api/assignments/${selId}`) } catch (e) { ast.detail = { error: e.message } } }
    }
    const list = st.asgList
    if (!list.length && !selId) { box.hidden = true; return }
    box.hidden = false
    if (HF.changed('assign', [list, ast.detail, selId])) HF.keep(box, () => {
      HF.fill(box,
        h('h2', {}, '맡긴 일'),
        list.length
          ? h('div', { class: 'alist' }, list.map((a) => h('a', { class: `arow${a.id === selId ? ' sel' : ''}`, href: `#assign-${a.id}` },
              apill(a.state), h('span', { class: 'grow' }, a.text), h('span', { class: 'sub' }, `${a.project ? `${a.project}, ` : ''}작업 #${a.task_id}`))))
          : h('p', { class: 'sub' }, '도는 중이거나 확인을 기다리는 맡긴 일이 없어요.'),
        ast.detail ? assignDetail(ast.detail) : null)
    })
    if (selId && ast.scrolled !== selId) { ast.scrolled = selId; box.scrollIntoView({ block: 'start' }) }
    if (!selId) ast.scrolled = null
  }

  function changesView(ch) {
    const { h } = HF
    if (!ch || !ch.git) return h('p', { class: 'sub' }, 'git 저장소가 아니라 바뀐 내용을 비교할 수 없어요. 진행 기록에서 확인하세요.')
    if (ch.gone) return HF.block('바뀐 내용', h('p', { class: 'sub' }, '복사본은 정리했어요.'))
    if (ch.error) return HF.block('바뀐 내용', h('p', { class: 'error' }, `바뀐 내용을 읽지 못했어요: ${ch.error}`))
    const cls = (l) => (l.startsWith('+++') || l.startsWith('---') || l.startsWith('diff ') ? 'dh' : l.startsWith('+') ? 'da' : l.startsWith('-') ? 'dd' : l.startsWith('@@') ? 'dk' : '')
    return HF.block(ch.copy ? '바뀐 내용 (복사본, 원래 폴더에는 승인할 때 들어가요)' : '바뀐 내용 (맡긴 뒤, 아직 커밋 안 됨)', h('div', { class: 'changes' },
      ch.stat ? h('pre', { class: 'stat' }, ch.stat) : h('p', { class: 'sub' }, '고친 파일이 없어요.'),
      ch.new_files?.length ? h('p', {}, h('b', {}, '새 파일 '), ch.new_files.join(', ')) : null,
      ch.diff ? h('details', { class: 'diffbox', 'data-k': 'diff' }, h('summary', {}, '바뀐 줄 보기'),
        h('pre', { class: 'diff' }, ch.diff.split('\n').map((l) => h('span', { class: cls(l) }, `${l}\n`))),
        ch.truncated ? h('p', { class: 'sub' }, '너무 길어서 앞부분만 보여요.') : null) : null,
      ch.copy ? null : h('p', { class: 'sub' }, '맡긴 뒤 이 폴더에서 직접 바꾼 것도 섞여 보일 수 있어요.')))
  }

  function assignDetail(d) {
    const { h } = HF
    if (d.error) return h('p', { class: 'error' }, d.error)
    const row = (k, v) => h('div', {}, h('dt', {}, k), h('dd', {}, v))
    const RUN = { running: '도는 중', success: '끝남', failed: '실패', stopped: '멈춤' }
    const btn = (action, label, cls) => h('button', { class: cls, type: 'button', onclick: () => decideAssign(d, action) }, label)
    const qs = asgQs(d)
    const take = ['running', 'review'].includes(d.state) ? h('button', { class: 'btn ghost', type: 'button', title: '이 맡긴 일의 대화를 앱 터미널에서 열어 직접 묻고 답해요', onclick: () => takeoverAssign(d) }, '앱 터미널에서 이어 하기') : null
    const copy = d.wt && !d.wt.gone ? d.wt : null
    const acts = d.state === 'review'
      ? [btn('approve', copy ? '승인 (원래 폴더에 넣기)' : '승인', 'btn'), btn('return', '돌려보내기', 'btn ghost'), copy ? btn('branch', '브랜치로 남기기', 'btn ghost') : null, btn('cancel', '그만두기', 'btn ghost'), take].filter(Boolean)
      : d.state === 'running' ? [btn('cancel', '멈추고 그만두기', 'btn ghost'), take] : []
    const ans = h('textarea', { id: `asg-answer-${d.id}`, rows: 3, placeholder: '답을 적어요. 같은 대화로 이어서 해요' })
    const ask = d.state === 'review' && qs.length ? h('div', { class: 'aask' },
      h('h4', {}, '답이 필요해요'),
      h('ol', {}, qs.map((q) => h('li', {}, q))),
      ans,
      h('div', { class: 'acts' }, h('button', { class: 'btn', type: 'button', onclick: () => decideAssign(d, 'answer', ans.value) }, '답하고 이어서'))) : null
    return h('div', { class: 'adetail' },
      h('div', { class: 'dhead' }, h('h3', {}, d.text), apill(d.state, qs.length), d.run_id ? h('a', { class: 'more', href: `#run-${d.run_id}` }, '진행 기록 보기') : null),
      ask,
      h('dl', { class: 'meta' },
        row('작업', `#${d.task_id}${d.project ? `, ${d.project}` : ''}`),
        row('방식', d.mode === 'continue' ? '그 일을 남긴 세션 이어서' : '새로 시작'),
        row('권한', d.power === 'edit' ? '고치기' : '조사만'),
        row('폴더', tilde(d.folder, st.graph?.home)),
        copy ? row('복사본', h('span', {}, `${tilde(copy.dir, st.graph?.home)} `,
          h('button', { class: 'btn ghost sm', type: 'button', title: '맡긴 일이 일하는 복사본 폴더를 Finder 에서 열어요 (직접 돌려 볼 수 있어요)', onclick: () => HF.api(`/api/assignments/${d.id}/open`, {}).catch((e) => HF.toast(e.message)) }, 'Finder'))) : null,
        row('회차', `${d.rounds}번째`),
        d.run_status ? row('실행', RUN[d.run_status] || d.run_status) : null),
      d.result ? h('p', { class: 'aresult' }, h('b', {}, '결과 '), d.result)
        : d.state === 'running' ? h('p', { class: 'sub' }, '도는 중이에요. 끝나면 결과가 여기에 나오고 알림이 와요.')
        : d.state === 'review' ? h('p', { class: 'sub' }, '결과 한 줄을 받지 못했어요. 진행 기록에서 마지막 답을 확인하세요.') : null,
      d.details?.length ? h('ul', { class: 'adone' }, d.details.map((x) => h('li', {}, x))) : null,
      d.feedback ? HF.block('보낸 의견', h('ul', {}, d.feedback.split('\n').map((f) => h('li', {}, f)))) : null,
      d.state === 'running' && d.rounds === 1 ? null : changesView(d.changes),
      acts.length ? h('div', { class: 'acts' }, acts) : null)
  }

  // 맡긴 일을 앱 터미널에서 이어 하기: 그 대화를 앱 터미널로 열고 맡긴 일은 그만둔다 (그 세션이 작업 기록을 닫음)
  async function takeoverAssign(d) {
    const copy = d.wt && !d.wt.gone ? '복사본에서 바꾼 내용을 원래 폴더에 넣고, 원래 폴더에서 대화를 이어 열어요. ' : ''
    if (!(await HF.ask({ title: '앱 터미널에서 이어 할까요?', body: `이 맡긴 일의 대화를 앱 터미널에서 열어 직접 묻고 답해요. ${d.state === 'running' ? '도는 실행은 멈추고, ' : ''}${copy}맡긴 일은 그만두고 그 세션이 이어서 해요. 끝나면 그 세션이 작업 #${d.task_id} 을 완료로 기록해요.`, ok: '앱 터미널에서 열기' }))) return false
    try {
      const q = await HF.api(`/api/assignments/${d.id}/takeover`, {})
      HF.toast('앱 터미널에서 이어서 열었어요')
      ast.detail = null
      HF.changed('assign', null)
      await loadAssignments()
      HF.go(`#session-${q.sid}`)
      return true
    } catch (e) {
      HF.toast(e.message)
      // 넣지 못하면 확인 대기로 되돌아온다
      ast.detail = null
      HF.changed('assign', null)
      await loadAssignments()
      return false
    }
  }

  // 맡긴 일 승인·브랜치로 남기기·돌려보내기·답하기·그만두기. 했으면 true
  async function decideAssign(d, action, text) {
    let feedback = null
    const copy = d.wt && !d.wt.gone
    const branchAsk = (why) => HF.ask({
      title: '브랜치로 남길까요?',
      body: `${why}복사본의 지금 모습을 브랜치 hudson/task-${d.task_id} 로 남기고 작업 #${d.task_id} 을 완료로 닫아요. 원래 폴더는 그대로 두니, 브랜치를 보고 직접 합치세요. 맡길 때 커밋하지 않았던 변경도 그 브랜치에 함께 들어가요.`,
      ok: '브랜치로 남기기',
    })
    if (action === 'answer') {
      feedback = String(text || '').trim()
      if (!feedback) { HF.toast('답을 적어 주세요'); return false }
    } else if (action === 'approve') {
      const body = copy
        ? `바뀐 내용을 원래 폴더(${tilde(d.folder, st.graph?.home)})에 넣고 작업 #${d.task_id} 을 완료로 닫아요. 커밋은 직접 하세요.`
        : `작업 #${d.task_id} 을 완료로 닫고 결과를 비고로 남겨요. 바뀐 내용은 직접 커밋하세요.`
      if (!(await HF.ask({ title: '승인할까요?', body, ok: '승인' }))) return false
    } else if (action === 'branch') {
      if (!(await branchAsk(''))) return false
    } else if (action === 'return') {
      const r = await HF.ask({ title: '돌려보낼까요?', body: '의견을 붙여 같은 대화를 이어 다시 맡겨요.', ok: '돌려보내기', fields: [{ label: '의견', value: '', multiline: true, placeholder: '예: 버튼 색은 그대로 두고 글자만 바꿔 줘' }] })
      if (!r) return false
      feedback = r[0]
    } else if (!(await HF.ask({ title: '그만둘까요?', body: `${d.state === 'running' ? '도는 실행을 멈춰요. ' : ''}작업은 남은 일로 그대로 둬요. ${copy ? '복사본에서 바꾼 내용은 버리고, 원래 폴더는 그대로예요. 남기려면 먼저 [브랜치로 남기기]를 쓰세요.' : '바뀐 파일은 되돌리지 않아요.'}`, ok: '그만두기', danger: true }))) return false
    try {
      let r = await HF.api(`/api/assignments/${d.id}/decide`, { action, feedback })
      if (r.conflict) {
        const files = (r.files || []).join(', ')
        if (!(await branchAsk(`그사이 원래 폴더에서 같은 곳이 바뀌어 바뀐 내용을 넣지 못했어요${files ? ` (${files})` : ''}. 아무것도 바꾸지 않았어요.\n\n`))) return false
        action = 'branch'
        r = await HF.api(`/api/assignments/${d.id}/decide`, { action })
      }
      HF.toast({
        approve: r.applied ? `승인했어요. 바뀐 파일 ${r.applied}개를 원래 폴더에 넣고 작업을 완료로 닫았어요` : '승인했어요. 작업을 완료로 닫았어요',
        branch: `브랜치 ${r.branch || ''} 로 남기고 작업을 완료로 닫았어요`,
        return: '돌려보냈어요. 다시 돌아요', answer: '답을 보냈어요. 같은 대화로 이어서 돌아요', cancel: '그만뒀어요',
      }[action])
      ast.detail = null
      HF.changed('assign', null)
      await loadAssignments()
      await refreshAssign(ast.id)
      return true
    } catch (e) { HF.toast(e.message); return false }
  }

  // 분류별로 묶기 (남은 일·중단은 펼친 채로)
  function taskList(tasks, opts) {
    const { h } = HF
    const kinds = ['todo', 'stopped', 'done', 'rejected'].filter((k) => tasks.some((t) => t.status === k))
    if (kinds.length <= 1) return h('div', { class: 'tlist' }, tasks.map((t) => taskRow(t, opts)))
    return h('div', { class: 'tlist' }, kinds.map((k) => {
      const list = tasks.filter((t) => t.status === k)
      return h('details', { class: 'tgroup', open: k === 'todo' || k === 'stopped' }, h('summary', {}, `${TASK[k]} ${list.length}`), list.map((t) => taskRow(t, opts)))
    }))
  }

  // ── 현황 ──

  // 긴 경로는 끝 두 칸만 (~/dev/hudson-fleet 처럼 짧으면 그대로)
  const shortPath = (p, home) => {
    const t = tilde(p, home)
    if (t.length <= 34) return t
    const parts = t.split('/').filter(Boolean)
    return `…/${parts.slice(-2).join('/')}`
  }

  function card(n, agents) {
    const { h } = HF
    const g = grp(n.status)
    const t = n.task
    const ctx = n.ctx > 0 ? n.ctx / (n.ctxMax || 1000000) : 0
    const pct = Math.round(ctx * 100)
    const app = n.kind === 'background' ? '뒤에서 도는 세션' : n.app || '?'
    const model = n.model ? `${modelName(n.model)}${n.effort ? ` ${n.effort}` : ''}` : ''
    const title = n.title || n.label || n.sessionId.slice(0, 8)
    const btn = cardButton(n, g, t, ctx, pct, app, model, title, agents)
    if (!n.menu) return btn
    // 바로 답하기: 카드 아래에 이어 붙인다 (카드는 버튼이라 그 안에 버튼을 넣지 않는다)
    const onDone = (r, focus) => {
      HF.changed('live', null)
      setTimeout(async () => {
        st.forceLive = true
        await live.tick()
        if (focus) document.querySelector(`.scardbox[data-sid="${n.sessionId}"] .mcard`)?.focus()
      }, 150)
    }
    return h('div', { class: 'scardbox', 'data-sid': n.sessionId }, btn, HF.menuCard({ sid: n.sessionId, title, agent: n.agent, menu: n.menu }, { head: false, onDone }))
  }

  function cardButton(n, g, t, ctx, pct, app, model, title, agents) {
    const { h } = HF
    return h('button', { type: 'button', class: `scard ag-${n.agent || 'claude'} g-${g}${st.panel === n.sessionId ? ' sel' : ''}`, onclick: () => openPanel(n.sessionId), oncontextmenu: (e) => cardMenu(e, n) },
      h('div', { class: 'shead' }, gpill(g), agents ? h('span', { class: 'sagents' }, `서브에이전트 ${agents}`) : null),
      h('div', {},
        h('b', { class: 'stitle', title }, title),
        n.title && n.label && n.title !== n.label ? h('span', { class: 'sname2' }, n.label) : null),
      t ? h('div', { class: `snow s-${t.status}` },
        h('span', { class: 'snl' }, t.status === 'todo' ? '지금 하는 일' : `마지막 작업 (${TASK[t.status] || t.status})`),
        h('p', { class: 'stask', title: t.text }, t.text))
        : h('p', { class: 'snone' }, '아직 기록한 작업이 없어요'),
      h('div', { class: 'sfoot' },
        h('span', { class: 'smeta2', title: `${app}${model ? `, ${model}` : ''} · ${tilde(n.cwd, st.graph.home)}` }, [app, model, shortPath(n.cwd, st.graph.home)].filter(Boolean).join(' · ')),
        ctx ? h('span', { class: 'sctx', title: `컨텍스트 ${pct}%, ${tok(n.ctx)} / ${tok(n.ctxMax)}` },
          h('span', { class: `cbar${ctx > 0.8 ? ' warn' : ''}`, role: 'img', 'aria-label': `컨텍스트 ${pct}%` }, h('span', { style: `width:${Math.min(100, pct)}%` })), `${pct}%`) : null))
  }

  function renderLive() {
    const { h } = HF
    const g = st.graph
    const sessions = liveSessions()
    const autos = {}
    for (const n of g.nodes) if (n.type === 'session' && n.kind === 'auto' && !DEAD.includes(n.status)) (autos[n.cwd] ||= []).push(n)
    const agents = {}
    for (const n of g.nodes) if (n.type === 'agent' && n.status !== 'done') agents[n.sid] = (agents[n.sid] || 0) + 1
    const count = (k) => sessions.filter((n) => grp(n.status) === k).length
    const subs = Object.values(agents).reduce((a, b) => a + b, 0)
    // 숫자 칸: 나를 기다리는 일(답·승인·확인·실패) · 일하는 중 · 남은 작업. 상태 색은 점과 숫자에만
    const w = st.waitInfo || { ask: 0, approve: 0, review: 0, fail: 0 }
    const waitN = count('wait') + w.approve + w.review + w.fail
    const working = sessions.filter((n) => grp(n.status) === 'work').map((n) => n.title || n.label || n.sessionId.slice(0, 8))
    const tile = (cls, name, n, sub) => h('div', { class: `ltile ${cls}` }, h('span', { class: 'lt-name' }, h('span', { class: 'lt-dot', 'aria-hidden': 'true' }), name), h('b', {}, String(n)), h('span', { class: 'lt-sub', title: sub }, sub))
    const waitSub = [count('wait') ? `답 기다림 ${count('wait')}` : '', w.approve ? `승인 ${w.approve}` : '', w.review ? `맡긴 일 확인 ${w.review}` : '', w.fail ? `실패 ${w.fail}` : ''].filter(Boolean).join(' · ') || '없어요'
    $('live-tiles').replaceChildren(
      tile(`t-wait${waitN ? ' hot' : ''}`, '나를 기다리는 일', waitN, waitSub),
      tile('t-work', '일하는 중', working.length, working.length ? working.slice(0, 2).join(' · ') + (working.length > 2 ? ` 외 ${working.length - 2}` : '') : '일하는 세션이 없어요'),
      tile('t-todo', '남은 작업', st.todoN ?? '–', st.todoN ? `${st.todoProjects || 0}개 프로젝트${subs ? ` · 서브에이전트 ${subs}` : ''}` : (subs ? `서브에이전트 ${subs}` : '남은 일이 없어요')))
    const sum = $('live-sum')
    if (sum) sum.textContent = [`열린 세션 ${sessions.length}`, count('wait') ? `답 기다림 ${count('wait')}` : '', `일하는 중 ${count('work')}`, st.todoN != null ? `남은 작업 ${st.todoN}` : ''].filter(Boolean).join(' · ')
    const order = { wait: 0, work: 1, idle: 2 }
    sessions.sort((a, b) => order[grp(a.status)] - order[grp(b.status)])
    $('live-cards').replaceChildren(
      ...(sessions.length ? sessions.map((n) => card(n, agents[n.sessionId])) : [h('p', { class: 'sub' }, '지금 열려 있는 Claude Code 세션이 없어요.')]),
      ...Object.entries(autos).map(([cwd, list]) => h('p', { class: 'auto' }, `자동 호출 ${list.length}개 실행 중, ${tilde(cwd, g.home)}`)))
  }

  async function refreshTodo() {
    const { h } = HF
    let rows
    try { rows = await HF.api('/api/todo') } catch { return }
    if (!HF.changed('todo', [rows, st.projects, st.todoProject, liveSessions().map((n) => n.sessionId)])) return
    const counts = {}
    for (const r of rows) counts[r.project_id || 0] = (counts[r.project_id || 0] || 0) + 1
    const names = Object.fromEntries(st.projects.map((p) => [p.id, p.name]))
    if (st.todoProject && st.todoProject !== '0' && !names[st.todoProject]) st.todoProject = ''
    const pick = h('select', { 'aria-label': '프로젝트로 보기', onchange: (e) => { st.todoProject = e.target.value; store.set('todoproj', st.todoProject); refreshTodo() } },
      h('option', { value: '' }, `전체 ${rows.length}`),
      counts[0] ? h('option', { value: '0', selected: st.todoProject === '0' }, `프로젝트 없음 ${counts[0]}`) : null,
      Object.keys(counts).filter((k) => k !== '0' && names[k]).map((k) => h('option', { value: k, selected: st.todoProject === k }, `${names[k]} ${counts[k]}`)))
    const shown = rows.filter((r) => st.todoProject === '' || String(r.project_id || 0) === st.todoProject)
    if (st.todoN !== rows.length || st.todoProjects !== Object.keys(counts).filter((k) => k !== '0').length) {
      st.todoN = rows.length
      st.todoProjects = Object.keys(counts).filter((k) => k !== '0').length
      HF.changed('live', null)
      renderLive()
    }
    // 프로젝트별로 묶어 한 줄씩: 할 일 글이 먼저 보이고, 번호·종류·세션은 아래 작은 줄. 누르면 Tasks 옆 칸에서 맡기기·요청·닫기
    const groups = new Map()
    for (const r of shown) {
      const k = r.project_id && names[r.project_id] ? r.project_id : 0
      if (!groups.has(k)) groups.set(k, [])
      groups.get(k).push(r)
    }
    const keys = [...groups.keys()].sort((a, b) => (a === 0) - (b === 0) || String(names[a] || '').localeCompare(String(names[b] || '')))
    const row = (r) => {
      const a = st.asg[r.id]
      const sess = `${short(r.title || r.name || r.sid.slice(0, 8), 28)}${isLive(r.sid) ? ' (열림)' : ''}`
      return h('a', { class: 'trow2', href: `#task-${r.id}`, title: 'Tasks 에서 열기' },
        h('span', { class: 'tid' }, `#${r.id}`),
        h('span', { class: 'ttext2', title: r.text }, r.text),
        r.tag ? h('span', { class: 'ttag' }, r.tag) : h('span', {}),
        h('span', { class: 'tsess', title: `세션 ${sess}` }, sess),
        a ? h('span', { class: `pill asg-${a.state}${asgQs(a).length ? ' asg-ask' : ''}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), asgText(a)) : h('span', { class: 'topen', 'aria-hidden': 'true' }, '열기 ›'))
    }
    $('todo-head').replaceChildren(h('div', {}, h('h2', {}, `남은 작업 ${shown.length}`), h('p', { class: 'sub' }, '누르면 Tasks 에서 자세히 보고 세션에 요청하거나 맡길 수 있어요.')), pick)
    HF.fill($('todo-list'), shown.length
      ? keys.map((k) => h('section', { class: 'tgroup2' },
          h('h3', {}, k ? names[k] : '프로젝트 없음', h('span', { class: 'bcount' }, String(groups.get(k).length))),
          groups.get(k).map(row)))
      : h('p', { class: 'sub' }, '남은 일이 없어요.'))
  }

  function openPanel(sid) {
    st.panel = st.panel === sid ? null : sid
    HF.changed('panel', null)
    renderLive()
    refreshPanel()
  }

  async function refreshPanel() {
    const { h } = HF
    const box = $('live-panel')
    if (!st.panel) { box.hidden = true; return }
    const want = st.panel
    let d
    try { d = await HF.api(`/api/session?sid=${encodeURIComponent(want)}`) } catch (e) { if (st.panel === want) HF.toast(e.message); return }
    if (st.panel !== want) return
    box.hidden = false
    const node = liveSessions().find((n) => n.sessionId === st.panel)
    if (!HF.changed('panel', [d, node?.status])) return
    const o = d.overview || {}
    const sid = st.panel
    const reload = () => { HF.changed('panel', null); refreshPanel(); HF.changed('todo', null); refreshTodo() }
    HF.keep(box, () => HF.fill(box,
      h('div', { class: 'dhead' },
        h('h2', {}, o.title || node?.label || sid.slice(0, 8)),
        node ? gpill(grp(node.status)) : h('span', { class: 'pill' }, '끝남'),
        h('button', { class: 'btn quiet sm', type: 'button', onclick: () => renameSession(sid, o.title || node?.label || '', !!node, reload) }, '이름 바꾸기'),
        h('a', { class: 'btn ghost sm linkbtn', href: `#session-${sid}` }, '대화 열기'),
        node ? h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => {
          if (!(await HF.ask({ title: '이 세션을 끝낼까요?', body: '하던 일이 멈춥니다.', ok: '세션 끝내기', danger: true }))) return
          try { const r = await HF.api('/api/stop', { sid }); HF.toast(r.text || '종료 신호를 보냈어요') } catch (e) { HF.toast(e.message) }
        } }, '세션 끝내기') : null),
      node ? null : h('p', { class: 'sub' }, '이 세션은 끝났어요.'),
      h('dl', { class: 'meta' },
        d.proc?.length ? h('div', {}, h('dt', {}, '프로세스'), h('dd', {}, d.proc.map((p) => p.name).join(' ← '))) : null,
        o.first ? h('div', {}, h('dt', {}, '시작'), h('dd', {}, String(o.first).slice(0, 16).replace('T', ' '))) : null,
        d.model ? h('div', {}, h('dt', {}, '모델'), h('dd', {}, modelLine(d), h('small', { class: 'sub' }, node ? '  바꾸려면 그 세션 창에서 /model, /effort' : '  [대화 열기]에서 다시 띄울 때 바꿀 수 있어요'))) : null,
        h('div', {}, h('dt', {}, '세션 id'), h('dd', { class: 'mono' }, sid))),
      HF.block(`작업 ${d.tasks.length}개`, d.tasks.length ? taskList(d.tasks, { edit: 'all', onChange: reload }) : h('p', { class: 'sub' }, '이 세션은 아직 기록한 작업이 없어요.')),
      // 최근 활동은 접어 둔다 (펼친 상태는 새로 그려도 유지). 대화 전체는 Sessions 탭에서
      d.activity?.length ? h('details', { class: 'tmore pact', open: st.actOpen || null, ontoggle: (e) => { st.actOpen = e.target.open } },
        h('summary', {}, `최근 활동 ${d.activity.length}줄: 이 세션이 쓴 도구와 결과, 주고받은 말 (대화 전체는 [대화 열기])`),
        eventList(d.activity)) : null))
  }

  // ── 남은 사용량 (Claude Code·Codex): 서버가 3분 동안 기억하므로 1분마다 물어도 실제로 묻는 것은 3분에 한 번 ──
  const ust = { at: 0, data: null, busy: false }
  async function refreshUsage(force = false) {
    if (ust.busy || (!force && Date.now() - ust.at < 60000)) return
    ust.busy = true
    try { ust.data = await HF.api(`/api/usage${force ? '?fresh=1' : ''}`, undefined, { timeout: 40000 }); ust.at = Date.now() } catch { /* 지난 것 그대로 */ } finally { ust.busy = false }
    renderUsage()
  }
  function renderUsage() {
    const { h } = HF
    const box = $('live-usage')
    const d = ust.data
    if (!box) return
    if (!d) { box.replaceChildren(h('span', { class: 'sub' }, '사용량을 읽는 중…')); return }
    const when = (l) => {
      if (l.resets) return l.resets
      if (!l.resets_at) return ''
      const t = new Date(l.resets_at * 1000)
      const hm = `${pad2(t.getHours())}:${pad2(t.getMinutes())}`
      return t.toDateString() === new Date().toDateString() ? `오늘 ${hm}` : `${t.getMonth() + 1}/${t.getDate()} ${hm}`
    }
    const row = (name, u, plan) => {
      if (!u) return null
      const head = h('span', { class: 'uname' }, h('b', {}, name), plan ? h('span', { class: 'sub' }, plan) : null)
      if (!u.ok) return h('div', { class: 'urow' }, head, h('span', { class: 'sub' }, u.note || '사용량을 읽지 못했어요'))
      return h('div', { class: 'urow' }, head, h('div', { class: 'ulims' }, u.limits.map((l) => {
        const left = 100 - l.used
        return h('span', { class: `ulim${l.used >= 90 ? ' hot' : ''}`, title: `${l.label}: ${l.used}% 씀${when(l) ? `, ${when(l)} 에 초기화` : ''}` },
          h('span', { class: 'ulabel' }, l.label),
          h('span', { class: 'ubar', 'aria-hidden': 'true' }, h('span', { style: `width:${l.used}%` })),
          h('b', {}, `${left}% 남음`),
          when(l) ? h('span', { class: 'sub' }, `${when(l)} 초기화`) : null)
      })))
    }
    const planName = (p) => (p === '구독' || !p ? p : String(p).replace(/^./, (c) => c.toUpperCase()))
    box.replaceChildren(
      row('Claude Code', d.claude, planName(d.claude?.plan)),
      row('Codex', d.codex, planName(d.codex?.plan)),
      row('Antigravity', d.antigravity, null),
      h('button', { class: 'btn quiet sm ure', type: 'button', title: '지금 다시 읽기', disabled: ust.busy, onclick: () => refreshUsage(true) }, ust.busy ? '읽는 중…' : '새로 읽기'))
  }

  const live = {
    async tick(assignId) {
      refreshUsage()
      await Promise.all([loadProjects(), loadAssignments(), HF.api('/api/waiting').then((d) => { st.waitInfo = { approve: (d.waiting || []).length, review: (d.reviews || []).length, fail: (d.failures || []).length } }).catch(() => {})])
      let g
      try { g = await HF.api('/api/live') } catch { return }
      st.graph = g
      const force = st.forceLive
      st.forceLive = false
      if ((force || !HF.handsOn($('live-cards'))) && HF.changed('live', [g, st.panel])) renderLive()
      await Promise.all([refreshTodo(), refreshPanel(), refreshAssign(assignId || null)])
    },
  }

  // ── PARA ──

  const pst = { tab: ['p', 'a', 'x'].includes(store.get('paratab', 'p')) ? store.get('paratab', 'p') : 'p', open: new Set(), data: null, flowSel: {} }

  // 프로젝트 흐름: 이 프로젝트 일을 한 세션들을 시간 순서로 놓고, 이어진 곳을 화살표로
  function flowGraph(pid, f) {
    const { h, s } = HF
    const ss = f.sessions
    if (!ss.length) return h('p', { class: 'sub' }, '이 프로젝트로 기록한 세션이 아직 없어요.')
    const W = 210, H = 84, GX = 70, P = 24, ARC = 34
    const longest = f.edges.reduce((m, e) => Math.max(m, Math.abs(ss.findIndex((x) => x.sid === e.to) - ss.findIndex((x) => x.sid === e.from))), 1)
    const top = P + (longest > 1 ? ARC + 18 : 18)
    const width = P * 2 + ss.length * W + (ss.length - 1) * GX
    const height = top + H + P
    const x = (i) => P + i * (W + GX)
    const idx = Object.fromEntries(ss.map((x2, i) => [x2.sid, i]))
    const marker = (id, color) => s('marker', { id, viewBox: '0 0 10 10', refX: 8, refY: 5, markerWidth: 6, markerHeight: 6, orient: 'auto-start-reverse' }, s('path', { d: 'M0 0 L10 5 L0 10 Z', fill: color }))
    const svg = s('svg', { class: 'edges', width, height, viewBox: `0 0 ${width} ${height}`, 'aria-hidden': 'true' },
      s('defs', {}, marker('pf-h', '#111214'), marker('pf-s', '#1f5eff'), marker('pf-n', '#a3a8af')))
    for (const e of f.edges) {
      const a = idx[e.from], b = idx[e.to]
      if (a == null || b == null || a === b) continue
      const cls = e.kind === 'handoff' ? 'pe h' : e.kind === 'switched' ? 'pe s' : 'pe n'
      const mk = e.kind === 'handoff' ? 'pf-h' : e.kind === 'switched' ? 'pf-s' : 'pf-n'
      let d, lx, ly
      if (Math.abs(b - a) === 1 && b > a) {
        const y = top + H / 2
        d = `M${x(a) + W} ${y} L${x(b) - 3} ${y}`
        lx = (x(a) + W + x(b)) / 2; ly = y - 8
      } else {
        const x1 = x(a) + W / 2, x2 = x(b) + W / 2, y = top - 2
        const lift = Math.min(ARC + 10, 18 + Math.abs(b - a) * 10)
        d = `M${x1} ${y} C${x1} ${y - lift} ${x2} ${y - lift} ${x2} ${y - 2}`
        lx = (x1 + x2) / 2; ly = y - lift + 4
      }
      svg.append(s('path', { d, class: cls, 'marker-end': `url(#${mk})` }))
      if (e.label) svg.append(s('text', { x: lx, y: ly, class: `pl ${e.kind}`, 'text-anchor': 'middle' }, e.label))
    }
    const sel = pst.flowSel[pid]
    const nodes = ss.map((n, i) => h('button', {
      type: 'button',
      class: `pnode${sel === n.sid ? ' sel' : ''}${n.todo ? ' has-todo' : ''}`,
      style: `left:${x(i)}px;top:${top}px;width:${W}px;height:${H}px`,
      onclick: () => { pst.flowSel[pid] = sel === n.sid ? null : n.sid; HF.changed('para', null); renderPara() },
      'aria-label': `${n.title || n.sid.slice(0, 8)} 세션, 작업 ${n.n}개`,
    },
      h('b', {}, short(n.title || n.name || n.sid.slice(0, 8), 22)),
      h('span', { class: 'sub' }, `${String(n.first || '').slice(5, 10).replace('-', '/')}${n.status && n.status !== 'closed' ? `, ${G[n.status] || n.status}` : ''}`),
      h('span', { class: 'pcounts' }, `완료 ${n.done || 0}${n.todo ? `, 남은 일 ${n.todo}` : ''}${n.stopped ? `, 중단 ${n.stopped}` : ''}`)))
    const picked = ss.find((n) => n.sid === sel)
    return h('div', { class: 'pflow' },
      h('div', { class: 'graph-wrap' }, h('div', { class: 'graph', style: `width:${width}px;height:${height}px` }, svg, ...nodes)),
      h('p', { class: 'sub legend' }, h('span', { class: 'lg h' }, '— 남은 일을 이어받음'), h('span', { class: 'lg s' }, '— /clear·/resume 으로 이어짐'), h('span', { class: 'lg n' }, '- - 시간 순서')),
      picked ? HF.block(`${short(picked.title || picked.sid.slice(0, 8), 40)} 세션이 이 프로젝트에서 한 일`, taskList(picked.tasks.map((t) => ({ ...t, project_id: pid })), { edit: false })) : null)
  }

  async function projectFlow(pid, host) {
    try {
      const f = await HF.api(`/api/project-flow?id=${pid}`)
      pst.flows = pst.flows || {}
      pst.flows[pid] = f
      host.replaceChildren(flowGraph(pid, f))
    } catch (e) { host.replaceChildren(HF.h('p', { class: 'sub' }, e.message)) }
  }

  // ── 커밋 기록: 코드 폴더 저장소의 나무 그림(모든 브랜치 최근 커밋) · 세션이 올린 push ──
  // 서버 /api/project-commits — graph.rows 마다 lane·pass(지나가는 줄)·ins(위에서 들어오는 줄)·outs(아래로 나가는 줄), 세션이 올린 커밋은 push
  const LANE_COLORS = ['#3b82f6', '#22c55e', '#f59e0b', '#a855f7', '#ec4899', '#06b6d4', '#84cc16', '#ef4444']
  const laneColor = (i) => LANE_COLORS[((i % LANE_COLORS.length) + LANE_COLORS.length) % LANE_COLORS.length]
  const SVGNS = 'http://www.w3.org/2000/svg'
  const svgEl = (tag, attrs) => { const e = document.createElementNS(SVGNS, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v)); return e }

  async function projectCommits(pid, host) {
    try {
      const d = await HF.api(`/api/project-commits?id=${pid}`)
      pst.commits = pst.commits || {}
      pst.commits[pid] = d
      host.replaceChildren(commitsView(pid, d, host))
    } catch (e) { host.replaceChildren(HF.h('p', { class: 'sub' }, e.message)) }
  }

  function commitsView(pid, d, host) {
    const { h } = HF
    const tab = store.get('committab', 'tree') === 'push' ? 'push' : 'tree'
    const pick = (t) => { store.set('committab', t); if (host) host.replaceChildren(commitsView(pid, d, host)) }
    const g = d.graph
    const all = d.pushes || []
    const mine = all.filter((p) => p.mine !== false)
    const shared = d.shared || []
    const rel = d.rel || ''
    const scopeAll = store.get('commitscope', 'mine') === 'all'
    const setScope = (v) => { store.set('commitscope', v); if (host) host.replaceChildren(commitsView(pid, d, host)) }
    const repo = g?.repo || d.folder
    const head = h('div', { class: 'chead' },
      h('div', { class: 'cseg' },
        h('button', { type: 'button', class: tab === 'tree' ? 'on' : '', onclick: () => pick('tree') }, '나무 그림'),
        h('button', { type: 'button', class: tab === 'push' ? 'on' : '', onclick: () => pick('push') }, mine.length ? `세션이 올린 push ${mine.length}` : '세션이 올린 push')),
      repo ? h('code', { class: 'sub crepo' }, rel ? `${repo}/${rel}` : repo) : null)
    const note = shared.length || rel ? h('div', { class: 'cshared' },
      shared.length ? h('b', {}, `이 저장소를 함께 쓰는 프로젝트: ${shared.map((x) => x.rel ? `${x.name} (${x.rel})` : x.name).join(' · ')}`) : null,
      h('span', { class: 'sub' }, rel ? `하위 폴더 ${rel} 안 파일을 바꾼 커밋만 이 프로젝트 것으로 봐요.` : 'push 할 때 세션이 하던 작업의 프로젝트로 나눠요. 어느 쪽인지 모르면 이 프로젝트에도 보여요.')) : null
    const scopeSeg = shared.length ? h('div', { class: 'cseg' },
      h('button', { type: 'button', class: scopeAll ? '' : 'on', onclick: () => setScope('mine') }, `이 프로젝트 ${mine.length}`),
      h('button', { type: 'button', class: scopeAll ? 'on' : '', onclick: () => setScope('all') }, `저장소 전체 ${all.length}`)) : null
    return h('div', { class: 'commits' }, head, note,
      tab === 'tree' ? commitTree(g) : h('div', { class: 'commits' }, scopeSeg, pushList(shared.length && scopeAll ? all : mine, rel)))
  }

  function commitTree(g) {
    const { h } = HF
    if (!g) return h('p', { class: 'sub' }, '코드 폴더를 정하면 그 저장소의 커밋을 나무 그림으로 보여 줘요.')
    if (!g.rows?.length) return h('p', { class: 'sub' }, g.error || '커밋이 아직 없어요.')
    const W = 14, H = 26, mid = 13, x = (l) => 9 + l * W
    const flt = ['all', 'mine', 'outside'].includes(store.get('treefilter', 'all')) ? store.get('treefilter', 'all') : 'all'
    const whoOf = (r) => r.who || (r.push ? 'session' : 'outside')
    const passes = (r) => flt === 'mine' ? r.push?.mine === true : flt === 'outside' ? whoOf(r) === 'outside' : true
    const count = (w) => g.rows.filter((r) => whoOf(r) === w).length
    const gw = Math.min(Math.max(g.lanes, 1), 12) * W + 10
    const rows = g.rows.map((r) => {
      const svg = svgEl('svg', { width: gw, height: H, viewBox: `0 0 ${gw} ${H}`, class: 'cgraph', 'aria-hidden': 'true' })
      for (const j of r.pass) svg.appendChild(svgEl('line', { x1: x(j), y1: 0, x2: x(j), y2: H, stroke: laneColor(j), 'stroke-width': 2 }))
      for (const j of r.ins) svg.appendChild(svgEl('path', { d: `M${x(j)} 0 C${x(j)} ${mid * 0.6} ${x(r.lane)} ${mid * 0.4} ${x(r.lane)} ${mid}`, stroke: laneColor(j), 'stroke-width': 2, fill: 'none' }))
      for (const k of r.outs) svg.appendChild(svgEl('path', { d: `M${x(r.lane)} ${mid} C${x(r.lane)} ${mid + mid * 0.6} ${x(k)} ${mid + mid * 0.4} ${x(k)} ${H}`, stroke: laneColor(k), 'stroke-width': 2, fill: 'none' }))
      const w = whoOf(r)
      svg.appendChild(w === 'claude'
        ? svgEl('path', { d: `M${x(r.lane)} ${mid - 5.5} L${x(r.lane) + 5.5} ${mid} L${x(r.lane)} ${mid + 5.5} L${x(r.lane) - 5.5} ${mid} Z`, fill: laneColor(r.lane) })
        : w === 'outside'
          ? svgEl('circle', { cx: x(r.lane), cy: mid, r: 3.5, fill: laneColor(r.lane) })
          : svgEl('circle', { cx: x(r.lane), cy: mid, r: 4, fill: 'var(--kffffff)', stroke: laneColor(r.lane), 'stroke-width': 2.2 }))
      return h('div', { class: `crow${r.push?.mine === false ? ' dim' : ''}${passes(r) ? '' : ' faded'}` }, svg,
        h('code', { class: 'csha' }, r.short),
        ...(r.refs || []).map((x) => h('span', { class: `cref ${x.kind}` }, x.kind === 'head' ? `● ${x.name}` : x.name)),
        h('span', { class: 'csubj', title: r.subject }, r.subject),
        w === 'claude' ? h('span', { class: 'pill cother', title: '커밋 끝에 Claude 표시가 있지만 어느 세션이 올렸는지 모름' }, 'Claude') : null,
        w === 'session' ? h('span', { class: 'sub', title: '이 세션이 어느 프로젝트 작업을 하던 중인지 기록이 없어요' }, '프로젝트 없음') : null,
        r.push ? (r.push.mine === false
          ? h('span', { class: 'pill cother', title: '다른 프로젝트의 세션이 올린 커밋' }, short(r.push.owner?.name || '다른 프로젝트', 24))
          : h('a', { class: 'pill cses', href: `#session-${r.push.sid}`, title: '이 커밋을 올린 세션 열기' }, short(r.push.title || '세션', 24))) : null,
        h('span', { class: 'sub cwho' }, `${r.author} · ${ago(r.at)}`))
    })
    const WHO = [['this', '이 프로젝트', '이 프로젝트 작업을 하던 세션이 올린 커밋'], ['other', '다른 프로젝트', '이 저장소를 함께 쓰는 다른 프로젝트의 세션이 올린 커밋'],
      ['session', '프로젝트 없는 세션', '세션이 올렸지만 어느 프로젝트 작업인지 모르는 커밋'], ['claude', 'Claude (세션 모름)', '커밋 끝에 Claude 표시가 있지만 세션 push 기록이 없는 커밋'],
      ['outside', '세션 밖', '사람이 직접, 다른 도구, GitHub 웹에서 생긴 커밋']]
    let wrap = null
    const setF = (v) => { store.set('treefilter', v); if (wrap) wrap.replaceWith(commitTree(g)) }
    const rowsEl = h('div', { class: 'ctree' }, ...rows)
    wrap = h('div', { class: 'commits' },
      h('div', { class: 'chead' },
        h('div', { class: 'cseg' },
          h('button', { type: 'button', class: flt === 'all' ? 'on' : '', onclick: () => setF('all') }, `모두 ${g.rows.length}`),
          h('button', { type: 'button', class: flt === 'mine' ? 'on' : '', onclick: () => setF('mine') }, `이 프로젝트 ${g.rows.filter((r) => r.push?.mine === true).length}`),
          h('button', { type: 'button', class: flt === 'outside' ? 'on' : '', onclick: () => setF('outside') }, `세션 밖 ${count('outside')}`)),
        h('div', { class: 'cwholist' }, ...WHO.filter(([k]) => count(k)).map(([k, name, why]) => h('span', { title: why }, h('i', { class: `cwho-${k}` }), `${name} ${count(k)}`)))),
      rowsEl,
      g.more ? h('p', { class: 'sub' }, `최근 ${g.rows.length}개만 보여요`) : null)
    return wrap
  }

  function pushList(pushes, rel) {
    const { h } = HF
    if (!pushes.length) return h('p', { class: 'sub' }, '세션이 이 저장소에 올린 push 가 아직 없어요. 세션에서 git push 하면 1분 안에 여기에 남아요 (지난 90일 치도 찾아 둬요).')
    return h('div', { class: 'cpushes' }, ...pushes.map((p) => {
      const commits = p.commits || []
      const link = (c) => p.web ? h('a', { href: `${p.web}/commit/${c.sha}`, target: '_blank', rel: 'noopener' }, h('code', {}, c.short)) : h('code', { class: 'sub' }, c.short)
      const other = p.mine === false ? (p.owner?.name || (rel ? '이 폴더 밖' : '다른 프로젝트')) : null
      return h('section', { class: other ? 'cpush dim' : 'cpush' },
        h('div', { class: 'sfhead' },
          h('span', { class: 'cref branch' }, p.ref),
          h('b', {}, p.old ? `커밋 ${commits.length}개` : `새 브랜치 · 커밋 ${commits.length}개`),
          p.sid ? h('a', { class: 'pill cses', href: `#session-${p.sid}`, title: '이 push 를 한 세션 열기' }, short(p.title || p.sid.slice(0, 8), 30)) : null,
          other ? h('span', { class: 'pill cother', title: '이 프로젝트가 아닌 것으로 본 push' }, other) : null,
          h('span', { class: 'sub', style: 'margin-left:auto' }, ago(p.ts)),
          p.web ? h('a', { class: 'sub', href: `${p.web}/commits/${encodeURIComponent(p.ref)}`, target: '_blank', rel: 'noopener' }, 'GitHub') : null),
        ...commits.slice(0, 6).map((c) => h('div', { class: 'cline' }, link(c), h('span', {}, c.subject))),
        commits.length > 6 ? h('p', { class: 'sub' }, `외 ${commits.length - 6}개`) : null,
        p.tasks?.length ? h('div', { class: 'chips' }, p.tasks.map((t) => h('a', { class: 'mfile', href: `#tasks-${t.id}`, title: '이때 한 작업' }, `#${t.id} ${short(t.text, 40)}`))) : null)
    }))
  }

  const post = async (path, body) => {
    try { await HF.api(path, body) } catch (e) { HF.toast(e.message); return false }
    HF.changed('para', null)
    para.tick()
    return true
  }
  // 만들기 칸들: 만들고 나면 비운다 (다시 그릴 때 HF.keep 이 쓰던 글을 되살리므로 id 로 찾아 비운다)
  const clearIds = (...ids) => { for (const id of ids) { const el = document.getElementById(id); if (el) el.value = '' } }

  // ── 프로젝트 구조도: 기능 지도(기획)·계층 구조도(개발) ──
  // 서버(/api/project-map)가 마지막 그림과 상자마다 지금 상태(연결된 작업의 Tasks 칸)를 준다. 그리는 동안은 3초마다 다시 읽는다.
  const MST = { done: '끝남', doing: '하는 중', todo: '남은 일', stopped: '멈춤', none: '기록 없음' }
  const TCOL = { todo: '남은 일', doing: '하는 중', review: '확인 대기', stopped: '멈춤', done: '끝남', rejected: '반려' }
  pst.maps = {}
  pst.mapUi = {}
  pst.mapHost = {}
  const mapUi = (pid) => (pst.mapUi[pid] = pst.mapUi[pid] || { tab: ['dev', 'erd', 'sec'].includes(store.get('maptab', 'plan')) ? store.get('maptab', 'plan') : 'plan', sel: null, model: 'sonnet', erdKeys: store.get('erdkeys', '') === '1' })

  function mapBox(pid) {
    const host = HF.h('div', { class: 'pmap' }, pst.maps[pid] ? mapView(pid, pst.maps[pid]) : HF.h('p', { class: 'sub' }, '불러오는 중…'))
    pst.mapHost[pid] = host
    loadMap(pid, host)
    return host
  }

  // 구조도에 쓸 모델: Claude Code·Codex·Antigravity 모델 전부 (깔리지 않은 에이전트는 고를 수 없게). 값은 Claude 는 "sonnet" 처럼, 나머지는 "codex:모델"·"agy:모델"
  let mapAgents = null
  const MAP_CLAUDE = ['sonnet', 'opus', 'haiku', 'fable']
  function mapModelGroups() {
    const a = mapAgents || []
    const claude = a.find((x) => x.id === 'claude')
    const cms = (claude?.models || []).filter((m) => MAP_CLAUDE.includes(m.id))
    const groups = [{ name: 'Claude Code', ok: true, opts: (cms.length ? cms : [{ id: 'sonnet', name: 'Sonnet' }, { id: 'opus', name: 'Opus' }]).map((m) => [m.id, m.id === 'opus' ? 'Opus (꼼꼼, 비쌈)' : m.name]) }]
    for (const id of ['codex', 'agy']) {
      const x = a.find((y) => y.id === id)
      if (x?.models?.length) groups.push({ name: x.name, ok: !!x.ok, opts: x.models.map((m) => [`${id}:${m.id}`, m.name]) })
    }
    return groups
  }
  const mapModelName = (spec) => {
    for (const g of mapModelGroups()) for (const [v, n] of g.opts) if (v === spec) return g.name === 'Claude Code' ? n.replace(/ \(.*\)$/, '') : `${g.name} ${n}`
    if (!spec) return 'Sonnet'
    const [ag, m] = spec.includes(':') ? spec.split(/:(.*)/s) : ['claude', spec]
    return ag === 'claude' ? m.replace(/^./, (c) => c.toUpperCase()) : `${ag === 'agy' ? 'Antigravity' : ag === 'codex' ? 'Codex' : ag} ${m}`
  }

  async function loadMap(pid, host = pst.mapHost[pid]) {
    if (!host) return
    if (!mapAgents) mapAgents = await loadAgents().catch(() => [])
    let m
    try { m = await HF.api(`/api/project-map?id=${pid}`) } catch (e) { host.replaceChildren(HF.h('p', { class: 'sub' }, e.message)); return }
    pst.maps[pid] = m
    host.replaceChildren(mapView(pid, m))
    if (m.running || m.security?.running || m.erd?.running) setTimeout(() => { if (host.isConnected) loadMap(pid, host) }, 3000)
  }

  async function pickRoot(pid, start) {
    let path = null
    try { path = (await HF.api('/api/pick-folder', { start: start || undefined }))?.path } catch {
      const r = await HF.ask({ title: '코드 폴더', body: '이 프로젝트의 코드가 있는 폴더 (절대 경로, 예: ~/dev/이름)', ok: '저장', fields: [{ label: '코드 폴더', value: start || '' }] })
      path = r?.[0]
    }
    if (!path) return
    if (await post('/api/project', { id: pid, folder: path })) { HF.toast('코드 폴더를 바꿨어요'); loadMap(pid) }
  }

  async function drawMap(pid) {
    try { await HF.api('/api/project-map', { id: pid, model: mapUi(pid).model }) } catch (e) { HF.toast(e.message); return }
    loadMap(pid)
  }

  // ── HTML 로 저장: 시스템 구성도·데이터 구조·기능을 한 장의 문서로 코드 폴더의 docs/architecture.html 에 ──
  // 그림은 화면과 같은 그림을 SVG 로 그대로 넣고, 그 그림에 쓰는 CSS 만 골라 넣어 파일 하나로 열린다
  const escHtml = (v) => String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c])
  const DOC_CSS = `
:root { color-scheme: light; }
body { margin: 0; background: #f4f5f7; color: #111214; font: 15px/1.6 -apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", "Noto Sans KR", sans-serif; }
main { max-width: 1240px; margin: 0 auto; padding: 40px max(5vw, 16px) 64px; }
header h1 { font-size: 34px; line-height: 1.15; letter-spacing: -.02em; margin: 0 0 8px; }
header p { margin: 0; color: #4a4e55; }
.meta { font-size: 13px; color: #5f636a; margin-top: 6px; }
section { background: #fff; border: 1px solid #dcdfe3; border-radius: 14px; padding: 22px 24px; margin-top: 22px; }
section h2 { font-size: 21px; margin: 0 0 6px; letter-spacing: -.01em; }
section > p { margin: 4px 0 12px; color: #4a4e55; max-width: 75ch; }
.chips { display: flex; flex-wrap: wrap; gap: 6px; margin: 6px 0 14px; }
.chips span { border: 1px solid #dcdfe3; border-radius: 999px; padding: 1px 10px; font-size: 13px; background: #f4f5f7; }
.fig { overflow-x: auto; border: 1px solid #e3e5e8; border-radius: 12px; background: #fbfbfc; padding: 8px; }
.fig svg { display: block; width: 100%; height: auto; margin: 0 auto; }
.legend { display: flex; flex-wrap: wrap; gap: 6px 16px; font-size: 12.5px; color: #4a4e55; margin-top: 10px; }
.legend span { display: inline-flex; align-items: center; gap: 6px; }
.tbl { overflow-x: auto; margin-top: 14px; }
table { border-collapse: collapse; width: 100%; font-size: 13.5px; }
th { text-align: left; font-weight: 600; color: #5f636a; border-bottom: 1px solid #dcdfe3; padding: 6px 8px; white-space: nowrap; }
td { border-bottom: 1px solid #eceef1; padding: 6px 8px; vertical-align: top; }
code { font: 12.5px ui-monospace, "SF Mono", Menlo, monospace; }
details { margin-top: 8px; }
details summary { cursor: pointer; font-weight: 600; }
.cols { font: 12.5px ui-monospace, "SF Mono", Menlo, monospace; color: #4a4e55; }
.feat h3 { font-size: 15.5px; margin: 14px 0 4px; }
.feat ul { margin: 0; padding-left: 18px; }
footer { margin-top: 28px; font-size: 12.5px; color: #5f636a; }
`
  function mapExportHtml(pid) {
    const m = pst.maps[pid]
    const mm = m.map
    const ed = m.erd?.data
    const name = m.project.name || '프로젝트'
    const svgText = (draw) => {
      const svg = draw.svg.cloneNode(true)
      svg.removeAttribute('class')
      svg.setAttribute('class', draw.svg.getAttribute('class'))
      svg.setAttribute('xmlns', 'http://www.w3.org/2000/svg')
      svg.setAttribute('width', draw.W)
      svg.setAttribute('height', draw.H)
      svg.setAttribute('style', `max-width:${draw.W}px`)
      svg.querySelectorAll('[tabindex]').forEach((n) => { n.removeAttribute('tabindex'); n.setAttribute('role', 'group') })
      svg.classList.remove('focus')
      svg.querySelectorAll('.hl, .sel').forEach((n) => n.classList.remove('hl', 'sel'))
      return new XMLSerializer().serializeToString(svg)
    }
    // 그림 CSS: 앱 스타일시트에서 그림에 쓰는 규칙만 (색 변수 포함)
    const rules = [...document.styleSheets].flatMap((ss) => { try { return [...ss.cssRules] } catch { return [] } })
    const css = rules.filter((r) => r.selectorText && (r.selectorText === ':root' || /svg\.(erd|sysd)|\.(erd|sysd)[ .]/.test(r.selectorText))).map((r) => r.cssText).join('\n')
    const blank = { sel: null, erdKeys: false }
    const sys = mm ? sysSvg(mm, blank, () => {}, null) : null
    const erd = ed?.tables.length ? erdSvg(ed, blank, () => {}) : null
    const legendHtml = (node) => node.outerHTML.replace(/class="elegend[^"]*"/, 'class="legend"')
    const when = new Date()
    const stamp = `${when.getFullYear()}-${pad2(when.getMonth() + 1)}-${pad2(when.getDate())} ${pad2(when.getHours())}:${pad2(when.getMinutes())}`
    const parts = []
    parts.push(`<header><h1>${escHtml(name)}</h1>${mm?.plan.summary ? `<p>${escHtml(mm.plan.summary)}</p>` : ''}<div class="meta">${escHtml(stamp)} 에 만듦${mm ? ` · 구조도 ${escHtml(mapModelName(mm.model))}` : ''}${ed ? ` · 데이터 구조 ${escHtml(mapModelName(ed.model))}` : ''}</div></header>`)
    if (sys) {
      const comps = mm.dev.layers.flatMap((l) => l.components.map((c) => ({ c, l })))
      const zoneName = (id) => mm.dev.zones?.find((z) => z.id === id)?.name || ''
      const nameOf = (id) => comps.find((x) => x.c.id === id)?.c.name || id
      parts.push(`<section id="system"><h2>시스템 구성도</h2>${mm.dev.summary ? `<p>${escHtml(mm.dev.summary)}</p>` : ''}${mm.dev.stack?.length ? `<div class="chips">${mm.dev.stack.map((x) => `<span>${escHtml(x)}</span>`).join('')}</div>` : ''}
<div class="fig">${svgText(sys)}</div>${legendHtml(sysLegend())}
<div class="tbl"><table><thead><tr><th>구성요소</th><th>종류</th><th>기술</th><th>어디서</th><th>맡은 일</th><th>파일</th></tr></thead><tbody>${comps.map(({ c, l }) => `<tr><td><b>${escHtml(c.name)}</b></td><td>${escHtml(SYS_KIND[sysKind(c, l)] || '')}</td><td>${escHtml(c.tech)}</td><td>${escHtml(zoneName(c.zone) || l.name)}</td><td>${escHtml(c.desc)}</td><td>${c.files.map((f) => `<code>${escHtml(f)}</code>`).join('<br>')}</td></tr>`).join('')}</tbody></table></div>
${mm.dev.links.length ? `<details><summary>연결 ${mm.dev.links.length}개</summary><div class="tbl"><table><thead><tr><th>부르는 쪽</th><th>불리는 쪽</th><th>잇는 방법</th></tr></thead><tbody>${mm.dev.links.map((k) => `<tr><td>${escHtml(nameOf(k.from))}</td><td>${escHtml(nameOf(k.to))}</td><td>${escHtml(k.label)}</td></tr>`).join('')}</tbody></table></div></details>` : ''}</section>`)
    }
    if (erd) {
      parts.push(`<section id="data"><h2>데이터 구조 (ERD)</h2>${ed.summary ? `<p>${escHtml(ed.summary)}</p>` : ''}<div class="meta">${escHtml([ed.db, `테이블 ${ed.tables.length}개`, `관계 ${erd.edges}개`].filter(Boolean).join(' · '))}</div>
<div class="fig">${svgText(erd)}</div>
<div class="legend"><span><b>‖</b> 꼭 하나</span><span><b>o|</b> 없거나 하나</span><span><b>o&lt;</b> 없거나 여럿</span><span>실선: DB 외래 키</span><span>점선: 코드로만 잇는 관계</span><span><code>name?</code> NULL 허용</span></div>
<div class="tbl"><table><thead><tr><th>테이블</th><th>담는 것</th><th>컬럼</th></tr></thead><tbody>${ed.tables.map((t) => `<tr><td><b>${escHtml(t.name)}</b>${t.group ? `<br><span class="meta">${escHtml(t.group)}</span>` : ''}</td><td>${escHtml(t.desc)}</td><td class="cols">${t.columns.map((c) => `${[c.pk && 'PK', c.fk && 'FK'].filter(Boolean).map((k) => `<b>${k}</b> `).join('')}${escHtml(c.name)}${c.null ? '?' : ''} <span style="color:#8a8f97">${escHtml(c.type)}</span>${c.fk ? ` → ${escHtml(c.fk)}` : ''}`).join('<br>')}</td></tr>`).join('')}</tbody></table></div></section>`)
    }
    if (mm?.plan.groups.length) {
      parts.push(`<section id="features" class="feat"><h2>기능</h2>${mm.plan.groups.map((g) => `<h3>${escHtml(g.name)}</h3>${g.desc ? `<p>${escHtml(g.desc)}</p>` : ''}<ul>${g.features.map((f) => `<li><b>${escHtml(f.name)}</b> — ${escHtml(f.desc)}</li>`).join('')}</ul>`).join('')}</section>`)
    }
    parts.push(`<footer>hudson-fleet 으로 만든 문서예요. 앱의 Projects → 구조도 → [HTML로 저장]을 다시 누르면 이 파일을 새로 써요.</footer>`)
    return `<!doctype html>
<html lang="ko">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="generator" content="hudson-fleet">
<title>${escHtml(name)} 시스템 구성도</title>
<style>${DOC_CSS}
${css}
</style>
</head>
<body><main>
${parts.join('\n')}
</main></body>
</html>
`
  }
  pst.mapSaved = {}
  async function exportMap(pid, force = false) {
    let html
    try { html = mapExportHtml(pid) } catch (e) { HF.toast(`문서를 만들지 못했어요: ${e.message}`); return }
    try {
      const r = await HF.api('/api/project-map/export', { id: pid, html, force: force || undefined })
      pst.mapSaved[pid] = r.path
      HF.toast(`HTML 로 저장했어요: ${HF.tilde(r.path)}`)
      const host = pst.mapHost[pid]
      if (host?.isConnected) host.replaceChildren(mapView(pid, pst.maps[pid]))
    } catch (e) {
      if (/이미 있어요/.test(e.message) && !force) {
        if (await HF.ask({ title: 'docs/architecture.html 이 이미 있어요', body: '이 앱이 만든 문서가 아니에요 (직접 만든 파일 같아요). 덮어쓸까요?', ok: '덮어쓰기', danger: true })) exportMap(pid, true)
        return
      }
      HF.toast(e.message)
    }
  }
  // 네이티브 앱의 [HTML로 저장]: 앱이 보이지 않는 웹 화면에서 부른다. 웹과 같은 문서를 만들어 저장하고 그 경로를 돌려준다 (실패하면 오류)
  window.hfExportMap = async (pid, force) => {
    if (!mapAgents) mapAgents = await loadAgents().catch(() => [])
    pst.maps[pid] = await HF.api(`/api/project-map?id=${pid}`)
    const r = await HF.api('/api/project-map/export', { id: pid, html: mapExportHtml(pid), force: force || undefined })
    return r.path
  }
  async function openExport(pid) {
    try { await HF.api('/api/project-map/export', { id: pid, open: true }) } catch (e) { HF.toast(e.message) }
  }

  async function drawErd(pid) {
    try { await HF.api('/api/project-map', { id: pid, model: mapUi(pid).model, kind: 'erd' }) } catch (e) { HF.toast(e.message); return }
    loadMap(pid)
  }

  const SEV = { high: '높음', medium: '보통', low: '낮음' }
  async function checkSecurity(pid) {
    try { await HF.api('/api/project-map', { id: pid, model: mapUi(pid).model, kind: 'security' }) } catch (e) { HF.toast(e.message); return }
    loadMap(pid)
  }
  async function findingTask(pid, check, finding) {
    let r
    try { r = await HF.api('/api/project-map/task', { id: pid, check, finding }) } catch (e) { HF.toast(e.message); return }
    HF.toast(`남은 일 #${r.task} 로 남겼어요 (Tasks 에서 맡기거나 세션에 요청할 수 있어요)`)
    loadMap(pid)
  }

  function mapView(pid, m) {
    const { h } = HF
    const ui = mapUi(pid)
    if (!ui.modelSet && m.map?.model) { ui.model = m.map.model; ui.modelSet = true }
    const again = () => { const host = pst.mapHost[pid]; if (host) host.replaceChildren(mapView(pid, pst.maps[pid])) }
    const folder = m.project.folder
    const eff = m.project.effective
    const mm = m.map
    const sec = m.security || {}
    const chk = sec.check
    const isSec = ui.tab === 'sec'
    const isErd = ui.tab === 'erd'
    const erd = m.erd || {}
    const ed = erd.data
    const when = (s) => { const d = new Date(s * 1000); return `${day(d.toISOString())}${d.toDateString() === new Date().toDateString() ? '' : ` ${pad2(d.getHours())}:${pad2(d.getMinutes())}`}` }
    const sevCount = (k) => (chk?.findings || []).filter((f) => f.severity === k).length
    const running = isSec ? sec.running : isErd ? erd.running : m.running
    const failed = isSec ? sec.failed : isErd ? erd.failed : m.failed
    const canRun = !!(folder || eff)
    const status = isErd
      ? (erd.running ? ['그리는 중… ', h('a', { href: `#run-${erd.running.run_id}` }, '진행 기록 보기')]
        : ed ? `${when(ed.created_at)}에 그림 · ${mapModelName(ed.model)} · ${ed.tables.length ? `테이블 ${ed.tables.length}개` : '데이터베이스 없음'}` : '아직 그리지 않았어요')
      : isSec
      ? (sec.running ? ['점검하는 중… ', h('a', { href: `#run-${sec.running.run_id}` }, '진행 기록 보기')]
        : chk ? `${when(chk.created_at)}에 점검 · ${chk.model === 'opus' ? 'Opus' : 'Sonnet'} · ${chk.findings.length ? ['high', 'medium', 'low'].filter(sevCount).map((k) => `${SEV[k]} ${sevCount(k)}`).join(' · ') : '찾은 문제 없음'}` : '아직 점검하지 않았어요')
      : (m.running ? ['그리는 중… ', h('a', { href: `#run-${m.running.run_id}` }, '진행 기록 보기')]
        : mm ? `${when(mm.created_at)}에 그림 · ${mapModelName(mm.model)}${mm.since ? ` · 그 뒤로 바뀐 작업 ${mm.since}개` : ''}` : '아직 그리지 않았어요')
    const action = isErd
      ? h('button', { class: 'btn sm', type: 'button', disabled: !!erd.running || !canRun, title: canRun ? '' : '코드 폴더를 먼저 정해 주세요', onclick: () => drawErd(pid) }, erd.running ? '그리는 중…' : ed ? '다시 그리기' : '데이터 구조 그리기')
      : isSec
      ? h('button', { class: 'btn sm', type: 'button', disabled: !!sec.running || !(folder || eff), title: folder || eff ? '' : '코드 폴더를 먼저 정해 주세요', onclick: () => checkSecurity(pid) }, sec.running ? '점검하는 중…' : chk ? '다시 점검' : '보안 점검')
      : h('button', { class: 'btn sm', type: 'button', disabled: !!m.running || !(folder || eff), title: folder || eff ? '' : '코드 폴더를 먼저 정해 주세요', onclick: () => drawMap(pid) }, m.running ? '그리는 중…' : mm ? '다시 그리기' : '구조도 그리기')
    const high = sevCount('high')
    const tabs = [['plan', '기능 지도'], ['dev', '시스템 구성도'], ['erd', ed?.tables.length ? `데이터 구조 ${ed.tables.length}` : '데이터 구조'], ['sec', chk?.findings.length ? `보안 점검 ${chk.findings.length}` : '보안 점검']]
    const rows = [
      h('div', { class: 'mrow' },
        h('span', { class: 'sub' }, '코드 폴더'),
        folder || eff ? h('code', {}, HF.tilde(folder || eff)) : h('span', {}, '정하지 않음'),
        !folder && eff ? h('span', { class: 'sub' }, '(작업한 세션의 폴더를 쓰는 중)') : null,
        h('button', { class: 'btn ghost sm', type: 'button', onclick: () => pickRoot(pid, folder || eff) }, folder ? '바꾸기' : '정하기'),
        h('span', { class: 'grow' }),
        pst.mapSaved?.[pid] ? h('span', { class: 'sub' }, '저장함: ', h('code', {}, HF.tilde(pst.mapSaved[pid]))) : null,
        pst.mapSaved?.[pid] ? h('button', { class: 'btn ghost sm', type: 'button', title: '이 Mac 의 기본 브라우저로 열어요', onclick: () => openExport(pid) }, '열기') : null,
        mm || ed?.tables.length ? h('button', { class: 'btn ghost sm', type: 'button', title: `시스템 구성도·데이터 구조·기능을 한 장의 HTML 로 ${HF.tilde(folder || eff || '')}/docs/architecture.html 에 저장해요`, onclick: () => exportMap(pid) }, 'HTML로 저장') : null),
      h('div', { class: 'mrow' },
        h('nav', { class: 'vtabs', role: 'tablist', 'aria-label': '구조도' }, tabs.map(([k, v]) =>
          h('button', { type: 'button', role: 'tab', class: `${ui.tab === k ? 'on' : ''}${k === 'sec' && high ? ' hot' : ''}`, 'aria-selected': ui.tab === k ? 'true' : 'false', onclick: () => { ui.tab = k; store.set('maptab', k); again() } }, v))),
        h('span', { class: 'sub grow' }, status),
        h('select', { 'aria-label': '쓸 모델', class: 'mmodel', disabled: !!running, onchange: (e) => { ui.model = e.target.value; ui.modelSet = true } },
          mapModelGroups().map((g) => h('optgroup', { label: g.ok ? g.name : `${g.name} (설치 안 됨)` },
            g.opts.map(([v, n]) => h('option', { value: v, selected: ui.model === v, disabled: !g.ok || null }, n))))),
        action),
      failed ? h('p', { class: 'merr' }, `지난번 ${isSec ? '점검' : '그리기'}가 실패했어요: ${failed.error || ''} `, failed.run_id ? h('a', { href: `#run-${failed.run_id}` }, '진행 기록') : null) : null,
    ]
    const pick = (id, tab, opt) => {
      if (opt && 'all' in opt) { ui.all = opt.all; again(); return }
      if (opt && 'filter' in opt) { ui.filter = opt.filter; again(); return }
      ui.sel = ui.sel === id && !tab ? null : id
      if (tab) { ui.tab = tab; store.set('maptab', tab) }
      again()
    }
    if (isSec) {
      rows.push(secView(pid, m, mm, pick))
      if (mm) renderMapSide(pid, mm, ui, pick)
      return h('div', { class: 'mapv' }, rows)
    }
    if (isErd) {
      rows.push(erdView(pid, m, mm, ui, pick))
      renderMapSide(pid, mm, ui, pick)
      return h('div', { class: 'mapv' }, rows)
    }
    if (!mm) {
      rows.push(h('p', { class: 'sub mempty' }, '[구조도 그리기]를 누르면 Claude 가 코드 폴더를 읽고(고치지 않아요) 이 프로젝트의 작업 기록과 함께 기능 지도와 시스템 구성도를 그려요. 그릴 때마다 Claude 를 한 번 써요.'))
      return h('div', { class: 'mapv' }, rows)
    }
    rows.push(ui.tab === 'plan' ? planView(mm, ui, pick) : devView(mm, ui, pick, chk))
    renderMapSide(pid, mm, ui, pick)
    if (mm.gone?.length) rows.push(h('p', { class: 'sub' }, `지난 그림에서 빠진 것: ${mm.gone.join(', ')}`))
    return h('div', { class: 'mapv' }, rows)
  }

  // 암호화 정리의 도구 종류 이름 (색은 style.css 의 .ck-*)
  const CRYPTO_KIND = { symmetric: '대칭 암호', hash: '해시', 'public-key': '공개 키', signature: '서명·확인', 'key-exchange': '키 교환', kdf: '비밀번호→열쇠', random: '무작위 값' }

  // 보안 점검 탭: 맨 위에 암호화 정리, 그 아래 찾은 문제를 위험도 순으로, 문제마다 왜·고치는 법·근거 파일·맡은 구성요소, [남은 일로 남기기]
  function secView(pid, m, mm, pick) {
    const { h } = HF
    const chk = m.security?.check
    if (!chk) {
      return h('p', { class: 'sub mempty' }, '[보안 점검]을 누르면 Claude 가 코드 폴더를 읽고(고치지 않아요) 비밀 값 노출, 권한 검사 빠짐, 입력 검사, 외부 명령·파일, 네트워크 노출 같은 문제를 근거 파일과 함께 찾아요. 결과 맨 위에는 이 프로젝트가 암호·서명·열쇠를 어디에 어떻게 쓰는지 정리해 보여 줘요. 구조도를 먼저 그려 두면 문제를 구성요소에 이어 보여 줘요. 점검할 때마다 Claude 를 한 번 써요.')
    }
    const comp = (id) => mm?.dev.layers.flatMap((l) => l.components).find((c) => c.id === id)
    // 맨 위: 암호화 정리 (문제가 아니라 지금 모습) — 쓰는 곳마다 무엇을 지키나·방식·도구 종류·근거
    const cr = chk.crypto
    const crypto = cr && (cr.summary || cr.uses?.length) ? h('section', { class: 'scrypto' },
      h('div', { class: 'sfhead' }, h('b', {}, '암호화 정리'), h('span', { class: 'sub' }, '문제가 아니라 지금 모습')),
      cr.summary ? h('p', {}, cr.summary) : null,
      ...(cr.uses || []).map((u) => h('div', { class: 'scuse' },
        h('div', { class: 'sfhead' }, h('b', {}, u.place), ...(u.kinds || []).map((k) => h('span', { class: `ckind ck-${k}` }, CRYPTO_KIND[k] || k))),
        u.protects ? h('p', { class: 'sub' }, u.protects) : null,
        u.how ? h('code', { class: 'schow' }, u.how) : null,
        u.files?.length ? h('div', { class: 'chips' }, u.files.map((x) => h('code', { class: 'mfile' }, x))) : null)),
      cr.notes?.length ? h('ul', { class: 'scnotes' }, cr.notes.map((n) => h('li', {}, n))) : null) : null
    return h('div', { class: 'msec' },
      crypto,
      chk.summary ? h('p', { class: 'msum' }, chk.summary) : null,
      chk.checked?.length ? h('p', { class: 'sub' }, `살펴본 것: ${chk.checked.join(' · ')}`) : null,
      chk.findings.length ? chk.findings.map((f) => {
        const c = comp(f.comp)
        return h('section', { class: `sfind sev-${f.severity}` },
          h('div', { class: 'sfhead' },
            h('span', { class: `pill sevp sev-${f.severity}` }, SEV[f.severity] || f.severity),
            h('b', {}, f.title),
            f.category ? h('span', { class: 'sub' }, f.category) : null,
            c ? h('button', { type: 'button', class: 'pill mjump', title: '시스템 구성도에서 보기', onclick: () => pick(c.id, 'dev') }, c.name) : null),
          f.why ? h('p', {}, f.why) : null,
          f.fix ? h('p', { class: 'sffix' }, h('b', {}, '고치는 법 '), f.fix) : null,
          h('div', { class: 'sfoot' },
            f.files?.length ? h('div', { class: 'chips' }, f.files.map((x) => h('code', { class: 'mfile' }, x))) : h('span'),
            f.task ? h('a', { class: 'btn ghost sm', href: `#tasks-${f.task}` }, `남은 일 #${f.task} 보기`)
              : h('button', { class: 'btn ghost sm', type: 'button', onclick: () => findingTask(pid, chk.id, f.id) }, '남은 일로 남기기')))
      }) : h('p', { class: 'sfok' }, '찾은 문제가 없어요.'),
      h('p', { class: 'sub' }, '자동 점검이라 놓친 것이 있을 수 있어요. 돈·개인 정보가 오가는 곳은 사람이 한 번 더 봐 주세요.'))
  }


  // ── 데이터 구조 (ERD): 흔히 쓰는 까마귀발(crow's foot) 표기 ──
  // 테이블 상자 = 머리(이름) + 컬럼 줄(PK·FK·UQ, 이름, 타입). 관계선은 FK 컬럼 줄 → 가리키는 컬럼 줄.
  // 끝 모양: ‖ 꼭 하나 · o| 없거나 하나 · o< 없거나 여럿. 실선은 DB 에 걸린 외래 키, 점선은 코드가 값으로만 잇는 관계.
  // 놓는 법: 가리켜지는(부모) 테이블이 왼쪽, 가리키는(자식) 테이블이 오른쪽 층으로. 관계가 없는 테이블은 아래에 따로
  const ER = { row: 22, head: 34, gapX: 120, gapY: 26, maxH: 1300 }
  const ERD_TINTS = ['#e9efff', '#e6f6ec', '#fff1dc', '#f1e9ff', '#ffe8ec', '#e2f4f7', '#f1f1e4']
  const erdText = (() => { let c = null; return (s, font) => { c = c || document.createElement('canvas').getContext('2d'); c.font = font; return c.measureText(String(s || '')).width } })()
  const ERD_MONO = '12px ui-monospace, "SF Mono", Menlo, monospace'
  const ERD_BOLD = '600 13.5px -apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", sans-serif'
  const fkParts = (fk) => { const i = fk.lastIndexOf('.'); return [fk.slice(0, i), fk.slice(i + 1)] }

  function erdLayout(erd, keysOnly) {
    const nodes = erd.tables.map((t) => {
      const rows = keysOnly ? t.columns.filter((c) => c.pk || c.fk) : t.columns
      // 이름이 시작하는 자리: 키 칸 (PK 이면서 FK 인 컬럼이 있으면 넓게)
      const kx = rows.some((c) => c.pk && c.fk) ? 54 : 38
      const w = Math.min(440, Math.max(180, erdText(t.name, ERD_BOLD) + 36 + (t.group ? erdText(t.group, '11.5px sans-serif') + 16 : 0),
        ...rows.map((c) => kx + erdText(`${c.name}${c.null ? '?' : ''}`, ERD_MONO) + 22 + erdText(c.type, ERD_MONO) + 12)))
      return { t, rows, kx, w: Math.ceil(w), h: ER.head + rows.length * ER.row + (rows.length ? 6 : 0), x: 0, y: 0 }
    })
    const byName = new Map(nodes.map((n) => [n.t.name, n]))
    const edges = []
    for (const n of nodes) for (const c of n.t.columns) {
      if (!c.fk) continue
      const [pt, pc] = fkParts(c.fk)
      const p = byName.get(pt)
      if (p) edges.push({ child: n, col: c, parent: p, pcol: pc })
    }
    const linked = new Set()
    for (const e of edges) { linked.add(e.child); linked.add(e.parent) }
    const main = nodes.filter((n) => linked.has(n))
    const lone = nodes.filter((n) => !linked.has(n))
    // 층: 자식은 부모보다 오른쪽 (돌고 도는 관계는 테이블 수에서 멈춤)
    const rank = new Map(main.map((n) => [n, 0]))
    for (let i = 0; i < main.length; i++) {
      let moved = false
      for (const e of edges) {
        if (e.child === e.parent) continue
        const r = rank.get(e.parent) + 1
        if (r > rank.get(e.child) && r < main.length) { rank.set(e.child, r); moved = true }
      }
      if (!moved) break
    }
    const R = main.length ? Math.max(...main.map((n) => rank.get(n))) : -1
    const cols = Array.from({ length: R + 1 }, (_, r) => main.filter((n) => rank.get(n) === r))
    // 층 안의 차례: 이웃 테이블의 평균 자리로 몇 번 맞춰 선이 덜 엇갈리게
    const nb = new Map(main.map((n) => [n, []]))
    for (const e of edges) if (e.child !== e.parent) { nb.get(e.child).push(e.parent); nb.get(e.parent).push(e.child) }
    const pos = new Map()
    const index = () => cols.forEach((c) => c.forEach((n, i) => pos.set(n, c.length > 1 ? i / (c.length - 1) : 0.5)))
    index()
    for (let sweep = 0; sweep < 6; sweep++) {
      const order = sweep % 2 ? [...cols.keys()].reverse() : [...cols.keys()]
      for (const r of order) {
        const bc = (n) => { const o = nb.get(n).filter((x) => rank.get(x) !== r); return o.length ? o.reduce((a, x) => a + pos.get(x), 0) / o.length : pos.get(n) }
        const keyed = cols[r].map((n) => [bc(n), n])
        keyed.sort((a, b) => a[0] - b[0])
        cols[r] = keyed.map((k) => k[1])
        index()
      }
    }
    // 너무 긴 층은 여러 줄기로 나눈다
    const sub = []
    for (const c of cols) {
      let cur = [], hh = 0
      for (const n of c) { if (cur.length && hh + n.h > ER.maxH) { sub.push(cur); cur = []; hh = 0 } cur.push(n); hh += n.h + ER.gapY }
      if (cur.length) sub.push(cur)
    }
    const heights = sub.map((c) => c.reduce((a, n) => a + n.h, 0) + ER.gapY * (c.length - 1))
    const H = heights.length ? Math.max(...heights) : 0
    let x = 24
    sub.forEach((c, i) => {
      const w = Math.max(...c.map((n) => n.w))
      let y = 24 + (H - heights[i]) / 2
      for (const n of c) { n.x = x; n.y = Math.round(y); y += n.h + ER.gapY }
      x += w + ER.gapX
    })
    let W = sub.length ? x - ER.gapX + 24 : 0
    let bottom = sub.length ? 24 + H : 0
    let loneY = null
    if (lone.length) {
      const maxW = Math.max(W, 1000)
      let lx = 24, ly = bottom + (sub.length ? 64 : 24), rowH = 0
      loneY = sub.length ? ly - 16 : null
      for (const n of lone) {
        if (lx > 24 && lx + n.w > maxW) { lx = 24; ly += rowH + ER.gapY; rowH = 0 }
        n.x = lx; n.y = ly; lx += n.w + 36; rowH = Math.max(rowH, n.h)
        W = Math.max(W, lx - 36 + 24)
      }
      bottom = ly + rowH
    }
    // 오른쪽 여백: 자기 참조·같은 줄기 안의 관계선은 상자 오른쪽으로 돌아 나간다
    return { nodes, edges, W: Math.max(W + 72, 320), H: bottom + 28, loneY }
  }

  // 관계선 끝 모양: x,y 는 상자 가장자리, d 는 상자 밖으로 나가는 쪽(+1 오른쪽, −1 왼쪽)
  function erdEnd(x, y, d, kind) {
    const p = []
    let ring = null
    if (kind === 'many') {
      const t = x + d * 13
      p.push(`M${t},${y}L${x},${y - 7}M${t},${y}L${x},${y + 7}`)
      ring = x + d * 19
    } else {
      p.push(`M${x + d * 8},${y - 7}V${y + 7}`)
      if (kind === 'one') p.push(`M${x + d * 13},${y - 7}V${y + 7}`)
      else ring = x + d * 17
    }
    return { d: p.join(''), ring }
  }

  function erdSvg(erd, ui, onPick) {
    const NS = 'http://www.w3.org/2000/svg'
    const el = (tag, attrs = {}, text) => { const e = document.createElementNS(NS, tag); for (const [k, v] of Object.entries(attrs)) if (v != null) e.setAttribute(k, v); if (text != null) e.textContent = text; return e }
    const L = erdLayout(erd, ui.erdKeys)
    const groups = [...new Set(erd.tables.map((t) => t.group).filter(Boolean))]
    const tint = (t) => (t.group ? ERD_TINTS[groups.indexOf(t.group) % ERD_TINTS.length] : ERD_TINTS[0])
    const svg = el('svg', { class: 'erd', viewBox: `0 0 ${L.W} ${L.H}`, role: 'img', 'aria-label': `데이터 구조: 테이블 ${erd.tables.length}개, 관계 ${L.edges.length}개` })
    const rowY = (n, col) => { const i = n.rows.findIndex((c) => c.name === col); return i < 0 ? n.y + ER.head / 2 : n.y + ER.head + 3 + i * ER.row + ER.row / 2 }
    const edgeLayer = el('g', { class: 'eedges' })
    const tableLayer = el('g')
    svg.append(edgeLayer, tableLayer)
    const edgeEls = []
    for (const e of L.edges) {
      const { child: c, parent: p } = e
      const cy = rowY(c, e.col.name), py = rowY(p, e.pcol)
      let px, cx, dp, dc
      if (c === p) { px = cx = p.x + p.w; dp = dc = 1 }
      else if (c.x >= p.x + p.w) { px = p.x + p.w; dp = 1; cx = c.x; dc = -1 }
      else if (c.x + c.w <= p.x) { px = p.x; dp = -1; cx = c.x + c.w; dc = 1 }
      else { px = p.x + p.w; cx = c.x + c.w; dp = dc = 1 }
      const k = dp === dc ? 48 + Math.min(80, Math.abs(cy - py) / 6) : Math.max(36, Math.abs(cx - px) / 2.2)
      const g = el('g', { class: `eedge${e.col.declared ? '' : ' logic'}`, 'data-a': c.t.id, 'data-b': p.t.id })
      g.append(el('title', {}, `${c.t.name}.${e.col.name} → ${e.col.fk}${e.col.declared ? '' : ' (제약 없이 코드로 이음)'}`))
      g.append(el('path', { class: 'eline', d: `M${px},${py}C${px + dp * k},${py} ${cx + dc * k},${cy} ${cx},${cy}` }))
      const ends = [erdEnd(px, py, dp, e.col.null ? 'zone' : 'one'), erdEnd(cx, cy, dc, e.col.unique || (e.col.pk && c.t.columns.filter((x) => x.pk).length === 1) ? 'zone' : 'many')]
      for (const [i, en] of ends.entries()) {
        g.append(el('path', { class: 'emark', d: en.d }))
        if (en.ring != null) g.append(el('circle', { class: 'ering', cx: en.ring, cy: i ? cy : py, r: 4 }))
      }
      edgeLayer.append(g)
      edgeEls.push(g)
    }
    if (L.loneY != null) tableLayer.append(el('text', { class: 'elone', x: 24, y: L.loneY }, '관계가 없는 테이블'))
    const tableEls = new Map()
    for (const n of L.nodes) {
      const t = n.t
      const g = el('g', { class: `etable${ui.sel === t.id ? ' sel' : ''}`, transform: `translate(${n.x},${n.y})`, tabindex: 0, role: 'button', 'aria-label': `${t.name} 테이블${t.desc ? `: ${t.desc}` : ''}` })
      g.append(el('rect', { class: 'ebox', width: n.w, height: n.h, rx: 8 }))
      g.append(el('path', { class: 'ehead', d: `M0,8a8,8 0 0 1 8,-8H${n.w - 8}a8,8 0 0 1 8,8V${ER.head}H0Z`, fill: tint(t) }))
      g.append(el('text', { class: 'ename', x: 12, y: 22 }, t.name))
      if (t.group) g.append(el('text', { class: 'egroup', x: n.w - 10, y: 21, 'text-anchor': 'end' }, t.group))
      n.rows.forEach((c, i) => {
        const y = ER.head + 3 + i * ER.row
        if (i % 2 === 1) g.append(el('rect', { class: 'ezebra', x: 1, y, width: n.w - 2, height: ER.row }))
        const keys = [c.pk && 'PK', c.fk && 'FK', !c.pk && !c.fk && c.unique && 'UQ'].filter(Boolean)
        if (keys.length) {
          const kt = el('text', { class: 'ekey', x: 10, y: y + 15 })
          keys.forEach((k, j) => kt.append(el('tspan', { class: `k-${k.toLowerCase()}`, dx: j ? 5 : null }, k)))
          g.append(kt)
        }
        g.append(el('text', { class: `ecol${c.pk ? ' pk' : ''}`, x: n.kx, y: y + 15 }, `${c.name}${c.null ? '?' : ''}`))
        g.append(el('text', { class: 'etype', x: n.w - 10, y: y + 15, 'text-anchor': 'end' }, c.type))
      })
      const hl = (on) => {
        svg.classList.toggle('focus', on)
        for (const ge of edgeEls) if (ge.dataset.a === t.id || ge.dataset.b === t.id) { ge.classList.toggle('hl', on); for (const id of [ge.dataset.a, ge.dataset.b]) tableEls.get(id)?.classList.toggle('hl', on) }
        g.classList.toggle('hl', on)
      }
      g.addEventListener('mouseenter', () => hl(true))
      g.addEventListener('mouseleave', () => { hl(false); if (ui.sel) selHl() })
      g.addEventListener('click', () => onPick(t.id))
      g.addEventListener('keydown', (ev) => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); onPick(t.id) } })
      tableLayer.append(g)
      tableEls.set(t.id, g)
    }
    const selHl = () => {
      const id = ui.sel
      if (!tableEls.has(id)) return
      svg.classList.add('focus')
      tableEls.get(id).classList.add('hl')
      for (const ge of edgeEls) if (ge.dataset.a === id || ge.dataset.b === id) { ge.classList.add('hl'); for (const x of [ge.dataset.a, ge.dataset.b]) tableEls.get(x)?.classList.add('hl') }
    }
    selHl()
    return { svg, W: L.W, H: L.H, edges: L.edges.length }
  }

  // 다른 도구에 붙여 넣기: Mermaid erDiagram (GitHub·Notion 이 그려 줌) · DBML (dbdiagram.io)
  function erdMermaid(erd) {
    const id = (s) => String(s).replace(/[^A-Za-z0-9_-]/g, '_') || 'x'
    const ty = (s) => String(s || 'unknown').replace(/[^A-Za-z0-9_()[\]-]/g, '_')
    const out = ['erDiagram']
    for (const t of erd.tables) for (const c of t.columns) {
      if (!c.fk) continue
      const [pt] = fkParts(c.fk)
      const one = c.unique || (c.pk && t.columns.filter((x) => x.pk).length === 1)
      out.push(`  ${id(pt)} ${c.null ? '|o' : '||'}${c.declared ? '--' : '..'}${one ? 'o|' : 'o{'} ${id(t.name)} : "${c.name}"`)
    }
    for (const t of erd.tables) {
      out.push(`  ${id(t.name)} {`)
      for (const c of t.columns) {
        const keys = [c.pk && 'PK', c.fk && 'FK', c.unique && !c.pk && 'UK'].filter(Boolean).join(', ')
        const note = c.note ? ` "${c.note.replace(/"/g, "'")}"` : ''
        out.push(`    ${ty(c.type)} ${id(c.name)}${keys ? ` ${keys}` : ''}${note}`)
      }
      out.push('  }')
    }
    return out.join('\n')
  }
  function erdDbml(erd) {
    const nm = (s) => (/^[A-Za-z_][A-Za-z0-9_]*$/.test(s) ? s : `"${String(s).replace(/"/g, '')}"`)
    const q = (s) => `'${String(s).replace(/\\/g, '\\\\').replace(/'/g, "\\'")}'`
    const out = []
    for (const t of erd.tables) {
      out.push(`Table ${nm(t.name)}${t.desc ? ` [note: ${q(t.desc)}]` : ''} {`)
      for (const c of t.columns) {
        const set = []
        if (c.pk) set.push('pk')
        if (c.unique && !c.pk) set.push('unique')
        if (!c.null && !c.pk) set.push('not null')
        if (c.fk) { const [pt, pc] = fkParts(c.fk); set.push(`ref: > ${nm(pt)}.${nm(pc)}`) }
        if (c.note) set.push(`note: ${q(c.note)}`)
        const type = c.type ? (/^[A-Za-z0-9_()]+$/.test(c.type.replace(/,\s*/g, ',')) ? c.type.replace(/,\s*/g, ',') : `"${c.type.replace(/"/g, '')}"`) : 'unknown'
        out.push(`  ${nm(c.name)} ${type}${set.length ? ` [${set.join(', ')}]` : ''}`)
      }
      out.push('}', '')
    }
    return out.join('\n').trim() + '\n'
  }

  function erdView(pid, m, mm, ui, pick) {
    const { h } = HF
    const ed = m.erd?.data
    if (!ed) {
      return h('p', { class: 'sub mempty' }, '[데이터 구조 그리기]를 누르면 에이전트가 코드 폴더의 스키마(SQL·마이그레이션·ORM 모델)를 읽고(고치지 않아요) 테이블·컬럼·키·관계를 흔히 쓰는 ERD(까마귀발 표기)로 그려요. 구조도를 먼저 그려 두면 테이블마다 읽고 쓰는 구성요소를 이어 보여 줘요. 그릴 때마다 에이전트를 한 번 써요.')
    }
    if (!ed.tables.length) {
      return h('div', { class: 'erdv' }, h('p', { class: 'msum' }, ed.summary || '데이터베이스를 찾지 못했어요.'), h('p', { class: 'sub' }, '이 코드 폴더에서 데이터베이스 스키마를 찾지 못했어요. 스키마가 다른 저장소에 있으면 코드 폴더를 그쪽으로 바꿔 다시 그려 주세요.'))
    }
    const draw = erdSvg(ed, ui, (id) => pick(id))
    const pan = pannable(draw, ui, 'erdV')
    const copy = async (text, btn) => {
      try { await navigator.clipboard.writeText(text); const t = btn.textContent; btn.textContent = '복사했어요'; setTimeout(() => { btn.textContent = t }, 1200) } catch { HF.toast('복사하지 못했어요') }
    }
    const legend = h('div', { class: 'elegend', 'aria-label': '표기' },
      h('span', {}, h('b', { class: 'eglyph' }, '‖'), '꼭 하나'),
      h('span', {}, h('b', { class: 'eglyph' }, 'o|'), '없거나 하나'),
      h('span', {}, h('b', { class: 'eglyph' }, 'o<'), '없거나 여럿'),
      h('span', {}, h('i', { class: 'eline-s' }), 'DB 외래 키'),
      h('span', {}, h('i', { class: 'eline-s logic' }), '코드로만 잇는 관계'),
      h('span', {}, h('code', {}, 'name?'), 'NULL 허용'))
    return h('div', { class: 'erdv' },
      ed.summary ? h('p', { class: 'msum' }, ed.summary) : null,
      h('div', { class: 'erdbar' },
        h('span', { class: 'sub grow' }, [ed.db, `테이블 ${ed.tables.length}개`, `관계 ${draw.edges}개`].filter(Boolean).join(' · ')),
        h('label', { class: 'echk' }, h('input', { type: 'checkbox', id: 'erd-keys', checked: ui.erdKeys || null, onchange: (e) => { ui.erdKeys = e.target.checked; store.set('erdkeys', ui.erdKeys ? '1' : ''); ui.erdV = null; pick(null, null, { all: ui.all }) } }), '키만 보기'),
        pan.controls,
        h('button', { class: 'btn ghost sm', type: 'button', title: 'Mermaid erDiagram — GitHub·Notion 에 붙이면 그림이 돼요', onclick: (e) => copy(erdMermaid(ed), e.currentTarget) }, 'Mermaid 복사'),
        h('button', { class: 'btn ghost sm', type: 'button', title: 'DBML — dbdiagram.io 에 붙이면 그림이 돼요', onclick: (e) => copy(erdDbml(ed), e.currentTarget) }, 'DBML 복사')),
      ed.new?.length ? h('p', { class: 'sub' }, `지난번보다 새로 생긴 테이블: ${ed.new.join(', ')}`) : null,
      ed.gone?.length ? h('p', { class: 'sub' }, `지난번에서 빠진 테이블: ${ed.gone.join(', ')}`) : null,
      pan.wrap,
      legend)
  }

  // 큰 그림 보기: 폭에 맞춤(한 번), [−]·[+]·[맞춤], 트랙패드 오므리기·⌘+휠 확대(가리킨 곳 중심), 빈 곳 끌어 옮기기.
  // 다시 그려도(상자를 고르면 다시 그린다) ui[key] 에 둔 배율·보던 자리를 지킨다
  function pannable(draw, ui, key) {
    const { h } = HF
    const st = (ui[key] = ui[key] || { zoom: 0, fit: false, scroll: null })
    const wrap = h('div', { class: 'erdwrap', tabindex: -1 }, draw.svg)
    const label = h('span', { class: 'sub ezoom' })
    const setZoom = (z) => {
      st.zoom = Math.max(0.3, Math.min(2, Math.round(z * 1000) / 1000))
      draw.svg.setAttribute('width', Math.round(draw.W * st.zoom))
      draw.svg.setAttribute('height', Math.round(draw.H * st.zoom))
      label.textContent = `${Math.round(st.zoom * 100)}%`
    }
    const fit = () => setZoom(Math.max(0.5, Math.min(1, (wrap.clientWidth - 4) / draw.W)))
    setZoom(st.zoom || 1)
    requestAnimationFrame(() => {
      if (!wrap.isConnected) return
      if (!st.fit) { st.fit = true; fit() }
      if (st.scroll) [wrap.scrollLeft, wrap.scrollTop] = st.scroll
    })
    // 떼어 낸 옛 그림도 (0,0) 으로 scroll 이벤트를 내므로 붙어 있을 때만 적는다
    wrap.addEventListener('scroll', () => { if (wrap.isConnected) st.scroll = [wrap.scrollLeft, wrap.scrollTop] })
    wrap.addEventListener('wheel', (e) => {
      if (!e.ctrlKey && !e.metaKey) return
      e.preventDefault()
      const r = wrap.getBoundingClientRect()
      const ox = e.clientX - r.left, oy = e.clientY - r.top
      const before = st.zoom
      const px = (wrap.scrollLeft + ox) / before, py = (wrap.scrollTop + oy) / before
      setZoom(before * Math.exp(-e.deltaY / 300))
      wrap.scrollLeft = px * st.zoom - ox
      wrap.scrollTop = py * st.zoom - oy
    }, { passive: false })
    let drag = null
    wrap.addEventListener('pointerdown', (e) => { if (e.button !== 0 || e.target.closest('.etable, .snode')) return; drag = { x: e.clientX, y: e.clientY, l: wrap.scrollLeft, t: wrap.scrollTop }; wrap.setPointerCapture(e.pointerId); wrap.classList.add('drag') })
    wrap.addEventListener('pointermove', (e) => { if (!drag) return; wrap.scrollLeft = drag.l - (e.clientX - drag.x); wrap.scrollTop = drag.t - (e.clientY - drag.y) })
    const stop = () => { drag = null; wrap.classList.remove('drag') }
    wrap.addEventListener('pointerup', stop)
    wrap.addEventListener('pointercancel', stop)
    const controls = h('div', { class: 'ezoombox' },
      h('button', { class: 'btn ghost sm', type: 'button', 'aria-label': '작게', onclick: () => setZoom(st.zoom - 0.1) }, '−'),
      label,
      h('button', { class: 'btn ghost sm', type: 'button', 'aria-label': '크게', onclick: () => setZoom(st.zoom + 0.1) }, '+'),
      h('button', { class: 'btn ghost sm', type: 'button', onclick: fit }, '맞춤'))
    return { wrap, controls }
  }

  // ── 시스템 구성도: 흔히 쓰는 C4 컨테이너 그림 모양 ──
  // 배치 영역(점선 경계) 안에 구성요소 상자: 사람은 사람 모양, DB 는 원통, 바깥 시스템은 회색, 나머지는 파란 상자.
  // 상자에는 이름 · [종류 · 기술] · 맡은 일. 화살표는 부르는 쪽 → 불리는 쪽, 선 위에 잇는 방법.
  // 예전 그림(배치 영역이 없음)은 층을 영역처럼, 종류는 이름·기술로 짐작해 그린다
  const SYSD = { w: 200, gapY: 22, padX: 18, head: 34, gapX: 110 }
  const SYS_KIND = { person: '사람', client: '화면·앱', web: '웹 서버', api: 'API', service: '서비스', worker: '백그라운드', cli: '명령줄', db: '데이터베이스', cache: '캐시', queue: '큐', storage: '파일 저장소', external: '바깥 시스템' }
  const ZONE_KIND = { user: '사용자 쪽', device: '기기', server: '서버', cloud: '클라우드', external: '바깥' }
  function sysKind(c, layer) {
    if (c.kind) return c.kind
    const t = `${c.name} ${c.tech} ${c.desc}`.toLowerCase()
    const ln = `${layer?.name || ''}`.toLowerCase()
    if (/redis|memcache|캐시/.test(t)) return 'cache'
    if (/sqlite|postgres|mysql|maria|mongo|dynamo|firestore|데이터베이스|database|db/.test(t)) return 'db'
    if (/바깥|외부|external|third/.test(ln)) return 'external'
    if (/파일|file|storage|s3|저장소/.test(t) && /저장|바깥|data|데이터/.test(ln)) return 'storage'
    if (/화면|ui|web|웹|front|브라우저|browser/.test(ln) || /화면|브라우저|tauri|react|vue|svelte/.test(t)) return 'client'
    if (/cli|명령/.test(t)) return 'cli'
    return 'service'
  }
  const wrapLines = (str, font, maxW, maxLines) => {
    const words = String(str || '').split(/\s+/).filter(Boolean)
    const lines = []
    let cur = ''
    const push = (w) => {
      const next = cur ? `${cur} ${w}` : w
      if (erdText(next, font) <= maxW) { cur = next; return }
      if (cur) lines.push(cur)
      cur = ''
      // 한 낱말이 너무 길면 글자 단위로 자른다
      let piece = ''
      for (const ch of w) { if (erdText(piece + ch, font) > maxW && piece) { lines.push(piece); piece = '' } piece += ch }
      cur = piece
    }
    for (const w of words) push(w)
    if (cur) lines.push(cur)
    if (lines.length > maxLines) { const keep = lines.slice(0, maxLines); let last = keep[maxLines - 1]; while (last && erdText(`${last}…`, font) > maxW) last = last.slice(0, -1); keep[maxLines - 1] = `${last}…`; return keep }
    return lines
  }
  const SYS_NAME = '600 13.5px -apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", sans-serif'
  const SYS_META = '11.5px -apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", sans-serif'
  const SYS_DESC = '12px -apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", sans-serif'

  function sysSvg(mm, ui, onPick, chk) {
    const NS = 'http://www.w3.org/2000/svg'
    const el = (tag, attrs = {}, text) => { const e = document.createElementNS(NS, tag); for (const [k, v] of Object.entries(attrs)) if (v != null) e.setAttribute(k, v); if (text != null) e.textContent = text; return e }
    const items = mm.dev.layers.flatMap((l) => l.components.map((c) => ({ c, layer: l, kind: sysKind(c, l) })))
    const legacy = !(mm.dev.zones || []).length
    // 열: 사람(경계 없음) → 배치 영역들 (예전 그림은 층) → 영역이 없는 것
    const cols = []
    const people = items.filter((it) => it.kind === 'person' && (legacy || !it.c.zone))
    if (people.length) cols.push({ zone: null, items: people })
    if (legacy) for (const l of mm.dev.layers) { const its = items.filter((it) => it.layer === l && !people.includes(it)); if (its.length) cols.push({ zone: { id: l.id, name: l.name, kind: '' }, items: its }) }
    else {
      for (const z of mm.dev.zones) { const its = items.filter((it) => it.c.zone === z.id); if (its.length) cols.push({ zone: z, items: its }) }
      const rest = items.filter((it) => !it.c.zone && !people.includes(it))
      if (rest.length) cols.push({ zone: { id: '_etc', name: '그 밖', kind: '' }, items: rest })
    }
    // 상자 크기
    const tw = SYSD.w - 24
    for (const it of items) {
      const c = it.c
      it.name = wrapLines(c.name, SYS_NAME, tw, 2)
      it.meta = `[${[SYS_KIND[it.kind] || '', c.tech].filter(Boolean).join(' · ')}]`
      // 넘치면 끝을 한 글자씩 줄이고 "…]" 로 닫는다 (예전에는 같은 두 글자를 떼고 붙여 끝나지 않았다)
      while (it.meta.length > 3 && erdText(it.meta, SYS_META) > tw) it.meta = `${it.meta.replace(/…?\]$/, '').slice(0, -1)}…]`
      it.desc = wrapLines(c.desc, SYS_DESC, tw, 3)
      const top = it.kind === 'person' ? 34 : it.kind === 'db' || it.kind === 'cache' ? 10 : 0
      it.top = top
      it.w = SYSD.w
      it.h = top + 12 + it.name.length * 17 + 3 + 15 + (it.desc.length ? 4 + it.desc.length * 15 : 0) + 12
    }
    const ids = new Map(items.map((it) => [it.c.id, it]))
    const links = mm.dev.links.filter((k) => ids.has(k.from) && ids.has(k.to))
    // 층(흐름 차례): 부르는 쪽이 왼쪽, 불리는 쪽이 오른쪽 (Graphviz·PlantUML 의 C4 그림처럼). 돌고 도는 연결은 끊고 가장 긴 길로
    const out = new Map(items.map((it) => [it, []]))
    for (const k of links) if (k.from !== k.to) out.get(ids.get(k.from)).push(ids.get(k.to))
    const order = [...items].sort((p, q) => (p.kind === 'person' ? 0 : p.kind === 'client' ? 1 : 2) - (q.kind === 'person' ? 0 : q.kind === 'client' ? 1 : 2))
    const back = new Set()
    const state = new Map()
    const dfs = (it) => {
      state.set(it, 1)
      for (const nx of out.get(it)) {
        if (state.get(nx) === 1) back.add(`${it.c.id}>${nx.c.id}`)
        else if (!state.get(nx)) dfs(nx)
      }
      state.set(it, 2)
    }
    for (const it of order) if (!state.get(it)) dfs(it)
    const rank = new Map(items.map((it) => [it, 0]))
    for (let i = 0; i < items.length; i++) {
      let moved = false
      for (const [a, list] of out) for (const b of list) if (!back.has(`${a.c.id}>${b.c.id}`) && rank.get(b) < rank.get(a) + 1) { rank.set(b, rank.get(a) + 1); moved = true }
      if (!moved) break
    }
    // 영역마다 층별 줄기
    for (const col of cols) {
      const rs = [...new Set(col.items.map((it) => rank.get(it)))].sort((p, q) => p - q)
      col.subs = rs.map((r) => col.items.filter((it) => rank.get(it) === r))
    }
    const seq = cols.flatMap((col) => col.subs)
    seq.forEach((sub, ci) => sub.forEach((it) => { it.col = ci }))
    // 줄기 안 차례: 이어진 상자의 평균 자리로 몇 번 맞춰 선이 덜 엇갈리게
    const nb = new Map(items.map((it) => [it, []]))
    for (const k of links) { nb.get(ids.get(k.from)).push(ids.get(k.to)); nb.get(ids.get(k.to)).push(ids.get(k.from)) }
    const pos = new Map()
    const index = () => seq.forEach((sub) => sub.forEach((it, i) => pos.set(it, sub.length > 1 ? i / (sub.length - 1) : 0.5)))
    index()
    for (let sweep = 0; sweep < 8; sweep++) {
      for (const sub of sweep % 2 ? [...seq].reverse() : seq) {
        const bc = (it) => { const o = nb.get(it).filter((x) => x.col !== it.col); return o.length ? o.reduce((a, x) => a + pos.get(x), 0) / o.length : pos.get(it) }
        const sorted = sub.map((it) => [bc(it), it]).sort((p, q) => p[0] - q[0]).map((k) => k[1])
        sub.splice(0, sub.length, ...sorted)
        index()
      }
    }
    seq.forEach((sub) => sub.forEach((it, i) => { it.row = i }))
    // 자리: 영역은 위를 맞추고, 영역 안 줄기는 가운데를 맞춘다
    const INNER = 76
    let x = 24
    const Y0 = 24
    const zoneBoxes = []
    for (const col of cols) {
      const pad = col.zone ? SYSD.padX : 0
      const top = Y0 + (col.zone ? SYSD.head + 6 : 0)
      const hs = col.subs.map((sub) => sub.reduce((a, it) => a + it.h, 0) + SYSD.gapY * (sub.length - 1))
      const tallest = Math.max(...hs)
      col.subs.forEach((sub, k) => {
        let y = top + (tallest - hs[k]) / 2
        for (const it of sub) { it.x = x + pad + k * (SYSD.w + INNER); it.y = Math.round(y); y += it.h + SYSD.gapY }
      })
      col.x = x
      col.w = col.subs.length * SYSD.w + (col.subs.length - 1) * INNER + pad * 2
      col.h = top - Y0 + tallest + (col.zone ? 18 : 0)
      if (col.zone) zoneBoxes.push(col)
      x += col.w + SYSD.gapX
    }
    const H = Math.max(120, ...cols.map((c) => c.h)) + Y0 * 2 + 10
    // 사람 열은 가운데로
    for (const col of cols) if (!col.zone) { const off = (H - Y0 * 2 - 10 - col.h) / 2; for (const it of col.items) it.y += Math.max(0, off) }
    const W = Math.max(360, x - SYSD.gapX + 24 + 60)
    const svg = el('svg', { class: 'sysd', viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': `시스템 구성도: 구성요소 ${items.length}개, 연결 ${links.length}개` })
    const defs = el('defs')
    for (const [id, cls] of [['sysa', 'sah'], ['sysah', 'sah hl']]) {
      const mk = el('marker', { id, viewBox: '0 0 10 10', refX: 9, refY: 5, markerWidth: 8, markerHeight: 8, orient: 'auto-start-reverse' })
      mk.append(el('path', { d: 'M0,0L10,5L0,10z', class: cls }))
      defs.append(mk)
    }
    svg.append(defs)
    for (const col of zoneBoxes) {
      const z = col.zone
      const g = el('g', { class: `szone${z.kind === 'external' ? ' ext' : ''}` })
      g.append(el('rect', { x: col.x, y: Y0, width: col.w, height: col.h, rx: 12 }))
      g.append(el('text', { class: 'szname', x: col.x + 14, y: Y0 + 22 }, z.name))
      if (ZONE_KIND[z.kind]) g.append(el('text', { class: 'szkind', x: col.x + col.w - 12, y: Y0 + 22, 'text-anchor': 'end' }, `[${ZONE_KIND[z.kind]}]`))
      svg.append(g)
    }
    // 선: 어느 옆으로 나가고 들어올지 정하고, 한 옆에 여럿이면 고르게 나눈다
    // 왼쪽 줄기 → 오른쪽 줄기는 옆으로, 같은 줄기에서 바로 아래·위면 위아래로, 떨어져 있으면 오른쪽으로 돌아 (사이 상자를 가로지르지 않게)
    const side = (a, b) => {
      if (a.col < b.col) return ['r', 'l']
      if (a.col > b.col) return ['l', 'r']
      if (Math.abs(a.row - b.row) === 1) return b.row > a.row ? ['b', 't'] : ['t', 'b']
      return ['r', 'r']
    }
    const ends = []
    const plan = links.map((k) => { const a = ids.get(k.from), b = ids.get(k.to); const [sa, sb] = side(a, b); const e = { k, a, b, sa, sb }; ends.push({ e, it: a, s: sa, other: b, end: 'a' }, { e, it: b, s: sb, other: a, end: 'b' }); return e })
    const groupsBy = new Map()
    for (const en of ends) { const key = `${en.it.c.id}|${en.s}`; if (!groupsBy.has(key)) groupsBy.set(key, []); groupsBy.get(key).push(en) }
    for (const list of groupsBy.values()) {
      const vert = list[0].s === 'l' || list[0].s === 'r'
      list.sort((p, q) => (vert ? (p.other.y + p.other.h / 2) - (q.other.y + q.other.h / 2) : (p.other.x + p.other.w / 2) - (q.other.x + q.other.w / 2)))
      list.forEach((en, i) => {
        const it = en.it
        const f = (i + 1) / (list.length + 1)
        const bodyTop = it.y + it.top
        const pt = en.s === 'r' ? [it.x + it.w, bodyTop + (it.h - it.top) * f] : en.s === 'l' ? [it.x, bodyTop + (it.h - it.top) * f] : en.s === 'b' ? [it.x + it.w * f, it.y + it.h] : [it.x + it.w * f, it.y + (it.kind === 'person' ? 0 : it.top)]
        en.e[en.end === 'a' ? 'pa' : 'pb'] = pt
      })
    }
    const edgeLayer = el('g')
    const nodeLayer = el('g')
    const labelLayer = el('g')
    svg.append(edgeLayer, nodeLayer, labelLayer)
    const dir = { r: [1, 0], l: [-1, 0], b: [0, 1], t: [0, -1] }
    const edgeEls = []
    const placed = items.map((it) => ({ x: it.x, y: it.y, width: it.w, height: it.h }))
    for (const e of plan) {
      const [x1, y1] = e.pa, [x2, y2] = e.pb
      const dist = Math.hypot(x2 - x1, y2 - y1)
      const kk = Math.max(28, Math.min(120, dist / 2.4))
      const c1 = [x1 + dir[e.sa][0] * kk, y1 + dir[e.sa][1] * kk], c2 = [x2 + dir[e.sb][0] * kk, y2 + dir[e.sb][1] * kk]
      const g = el('g', { class: 'sedge', 'data-a': e.a.c.id, 'data-b': e.b.c.id })
      g.append(el('title', {}, `${e.a.c.name} → ${e.b.c.name}${e.k.label ? `: ${e.k.label}` : ''}`))
      g.append(el('path', { class: 'sline', d: `M${x1},${y1}C${c1[0]},${c1[1]} ${c2[0]},${c2[1]} ${x2},${y2}`, 'marker-end': 'url(#sysa)' }))
      edgeLayer.append(g)
      edgeEls.push(g)
      if (e.k.label) {
        const at = (t) => { const u = 1 - t; return [u * u * u * x1 + 3 * u * u * t * c1[0] + 3 * u * t * t * c2[0] + t * t * t * x2, u * u * u * y1 + 3 * u * u * t * c1[1] + 3 * u * t * t * c2[1] + t * t * t * y2] }
        const lw = erdText(e.k.label, '11.5px sans-serif') + 10, lh = 17
        const hit = (r) => placed.some((q) => r.x < q.x + q.width + 2 && q.x < r.x + r.width + 2 && r.y < q.y + q.height + 2 && q.y < r.y + r.height + 2)
        const cand = []
        for (const t of [0.5, 0.42, 0.58, 0.34, 0.66, 0.26, 0.74, 0.18, 0.82]) for (const dy of [0, -12, 12, -24, 24]) { const [mx, my] = at(t); cand.push({ x: mx - lw / 2, y: my + dy - lh / 2, width: lw, height: lh }) }
        // 빈자리가 없으면 상자와 덜 겹치는 자리 (상자 이름을 가리지 않게)
        const over = (r) => placed.reduce((a, q) => a + Math.max(0, Math.min(r.x + r.width, q.x + q.width) - Math.max(r.x, q.x)) * Math.max(0, Math.min(r.y + r.height, q.y + q.height) - Math.max(r.y, q.y)), 0)
        const sp = cand.find((r) => !hit(r)) || cand.reduce((best, r) => (over(r) < over(best) ? r : best), cand[0])
        placed.push(sp)
        const lg = el('g', { class: 'slab', 'data-a': e.a.c.id, 'data-b': e.b.c.id })
        lg.append(el('rect', { x: sp.x, y: sp.y, width: sp.width, height: sp.height, rx: 4 }))
        lg.append(el('text', { x: sp.x + sp.width / 2, y: sp.y + 12.5, 'text-anchor': 'middle' }, e.k.label))
        labelLayer.append(lg)
        edgeEls.push(lg)
      }
    }
    const issues = (id) => (chk?.findings || []).filter((f) => f.comp === id)
    const nodeEls = new Map()
    for (const it of items) {
      const c = it.c
      const ext = it.kind === 'external'
      const cls = `snode k-${it.kind}${ext ? ' ext' : ''}${ui.sel === c.id ? ' sel' : ''}`
      const g = el('g', { class: cls, transform: `translate(${it.x},${it.y})`, tabindex: 0, role: 'button', 'aria-label': `${c.name} ${it.meta}${c.desc ? `: ${c.desc}` : ''}` })
      const bw = it.w, bh = it.h
      if (it.kind === 'person') {
        g.append(el('circle', { class: 'sbody', cx: bw / 2, cy: 17, r: 17 }))
        g.append(el('rect', { class: 'sbody', x: 0, y: it.top, width: bw, height: bh - it.top, rx: 22 }))
      } else if (it.kind === 'db' || it.kind === 'cache') {
        const ry = 9
        g.append(el('path', { class: 'sbody', d: `M0,${ry}A${bw / 2},${ry} 0 0 1 ${bw},${ry}V${bh - ry}A${bw / 2},${ry} 0 0 1 0,${bh - ry}Z` }))
        g.append(el('path', { class: 'srim', d: `M0,${ry}A${bw / 2},${ry} 0 0 0 ${bw},${ry}` }))
      } else if (it.kind === 'storage') {
        g.append(el('path', { class: 'sbody', d: `M0,8a6,6 0 0 1 6,-6H${bw * 0.38}l8,8H${bw - 6}a6,6 0 0 1 6,6V${bh - 6}a6,6 0 0 1 -6,6H6a6,6 0 0 1 -6,-6Z` }))
      } else if (it.kind === 'queue') {
        g.append(el('rect', { class: 'sbody', width: bw, height: bh, rx: bh / 2 > 26 ? 26 : bh / 2 }))
      } else {
        g.append(el('rect', { class: 'sbody', width: bw, height: bh, rx: it.kind === 'client' ? 4 : 10 }))
        if (it.kind === 'client') g.append(el('path', { class: 'srim', d: `M0,14H${bw}` }))
      }
      let ty = it.top + 12 + 13
      for (const line of it.name) { g.append(el('text', { class: 'sname', x: bw / 2, y: ty, 'text-anchor': 'middle' }, line)); ty += 17 }
      g.append(el('text', { class: 'smeta', x: bw / 2, y: ty + 1, 'text-anchor': 'middle' }, it.meta))
      ty += 15 + 4
      for (const line of it.desc) { g.append(el('text', { class: 'sdesc', x: bw / 2, y: ty + 1, 'text-anchor': 'middle' }, line)); ty += 15 }
      // 오른쪽 위: 작업 상태 점 · 보안 문제 수 · 새로 생김
      let rx = bw - 10
      const stt = mm.status?.[c.id]
      if (stt && stt !== 'none') { g.append(el('circle', { class: `sdot s-${stt}`, cx: rx, cy: it.top + 10, r: 4.5 }, null)); g.lastChild.append(el('title', {}, MST[stt] || stt)); rx -= 14 }
      const iss = issues(c.id)
      if (iss.length) { const t = `보안 ${iss.length}`; const w = erdText(t, '700 10px sans-serif') + 10; g.append(el('rect', { class: `ssec${iss.some((f) => f.severity === 'high') ? ' high' : ''}`, x: rx - w + 4, y: it.top + 3, width: w, height: 14, rx: 7 })); g.append(el('text', { class: 'ssect', x: rx - w / 2 + 4, y: it.top + 13.5, 'text-anchor': 'middle' }, t)); rx -= w + 4 }
      if (mm.new?.includes(c.id)) g.append(el('text', { class: 'snew', x: 10, y: it.top + 14 }, '새로'))
      const hl = (on) => {
        svg.classList.toggle('focus', on)
        for (const ge of edgeEls) if (ge.dataset.a === c.id || ge.dataset.b === c.id) { ge.classList.toggle('hl', on); for (const id of [ge.dataset.a, ge.dataset.b]) nodeEls.get(id)?.classList.toggle('hl', on) }
        g.classList.toggle('hl', on)
      }
      g.addEventListener('mouseenter', () => hl(true))
      g.addEventListener('mouseleave', () => { hl(false); selHl() })
      g.addEventListener('click', () => onPick(c.id))
      g.addEventListener('keydown', (ev) => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); onPick(c.id) } })
      nodeLayer.append(g)
      nodeEls.set(c.id, g)
    }
    const selHl = () => {
      const id = ui.sel
      if (!id) return
      if (nodeEls.has(id)) {
        svg.classList.add('focus')
        nodeEls.get(id).classList.add('hl')
        for (const ge of edgeEls) if (ge.dataset.a === id || ge.dataset.b === id) { ge.classList.add('hl'); for (const x of [ge.dataset.a, ge.dataset.b]) nodeEls.get(x)?.classList.add('hl') }
        for (const ge of edgeEls) if (ge.tagName === 'g' && ge.classList.contains('sedge') && ge.classList.contains('hl')) ge.querySelector('.sline')?.setAttribute('marker-end', 'url(#sysah)')
      } else {
        // 기능을 고르면 그 기능을 맡은 구성요소를
        const rel = items.filter((it) => it.c.features.includes(id))
        if (rel.length) { svg.classList.add('focus'); for (const it of rel) nodeEls.get(it.c.id)?.classList.add('hl') }
      }
    }
    selHl()
    return { svg, W, H, items: items.length, links: links.length, legacy }
  }

  // 그림 아래 표기: 모양마다 무엇인지
  function sysLegend() {
    const { h } = HF
    const NS = 'http://www.w3.org/2000/svg'
    const mini = (draw) => { const s = document.createElementNS(NS, 'svg'); s.setAttribute('viewBox', '0 0 28 18'); s.setAttribute('width', '28'); s.setAttribute('height', '18'); s.innerHTML = draw; return s }
    return h('div', { class: 'elegend slegend', 'aria-label': '표기' },
      h('span', {}, mini('<circle cx="14" cy="5" r="4.5" fill="#0d3f7a"/><rect x="5" y="9" width="18" height="9" rx="4.5" fill="#0d3f7a"/>'), '사람'),
      h('span', {}, mini('<rect x="1" y="2" width="26" height="14" rx="3" fill="#1f63c6"/>'), '이 시스템의 구성요소'),
      h('span', {}, mini('<path d="M3,5A11,3 0 0 1 25,5V13A11,3 0 0 1 3,13Z" fill="#1f63c6"/><path d="M3,5A11,3 0 0 0 25,5" fill="none" stroke="#fff" stroke-opacity=".6"/>'), '데이터베이스'),
      h('span', {}, mini('<rect x="1" y="2" width="26" height="14" rx="3" fill="#8b9099"/>'), '바깥 시스템'),
      h('span', {}, mini('<rect x="1.5" y="2.5" width="25" height="13" rx="3" fill="none" stroke="#8a94a6" stroke-dasharray="3 2"/>'), '배치 영역(어디서 도는지)'),
      h('span', {}, mini('<path d="M2,9H22" stroke="#5f6672" stroke-width="1.4"/><path d="M20,5L27,9L20,13z" fill="#5f6672"/>'), '부르는 쪽 → 불리는 쪽'))
  }

  function erdDetail(pid, mm, ui, pick) {
    const { h } = HF
    const ed = pst.maps[pid]?.erd?.data
    const t = ed?.tables.find((x) => x.id === ui.sel)
    if (!t) return null
    const byName = new Map(ed.tables.map((x) => [x.name, x]))
    const comps = (mm?.dev.layers || []).flatMap((l) => l.components)
    const uses = t.comps.map((id) => comps.find((c) => c.id === id)).filter(Boolean)
    const out = t.columns.filter((c) => c.fk).map((c) => ({ c, other: byName.get(fkParts(c.fk)[0]) }))
    const inn = ed.tables.flatMap((x) => x.columns.filter((c) => c.fk && fkParts(c.fk)[0] === t.name).map((c) => ({ c, other: x })))
    const jump = (x) => h('button', { type: 'button', class: 'pill mjump', onclick: () => pick(x.id) }, x.name)
    return h('div', { class: 'mdetail' },
      h('div', { class: 'mdhead' }, h('b', {}, t.name), h('span', { class: 'sub' }, `테이블${t.group ? ` · ${t.group}` : ''} · 컬럼 ${t.columns.length}개`),
        h('button', { class: 'btn ghost sm bclose', type: 'button', 'aria-label': '닫기', onclick: () => closeMapSide() }, '닫기')),
      t.desc ? h('p', {}, t.desc) : null,
      h('h4', {}, '컬럼'),
      h('div', { class: 'ecolwrap' }, h('table', { class: 'ecols' },
        h('thead', {}, h('tr', {}, h('th', {}, '키'), h('th', {}, '이름'), h('th', {}, '타입'), h('th', {}, 'NULL'), h('th', {}, '설명'))),
        h('tbody', {}, t.columns.map((c) => h('tr', {},
          h('td', {}, [c.pk && 'PK', c.fk && 'FK', c.unique && !c.pk && 'UQ'].filter(Boolean).join(' ')),
          h('td', {}, h('code', {}, c.name)),
          h('td', {}, h('code', { class: 'sub' }, c.type || '')),
          h('td', {}, c.null ? '허용' : ''),
          h('td', {}, c.fk ? h('span', {}, `→ ${c.fk}${c.declared ? '' : ' (코드로 이음)'}`) : null, c.fk && c.note ? ' · ' : null, c.note || null)))))),
      out.length ? [h('h4', {}, '가리키는 테이블'), h('ul', { class: 'mtlist' }, out.map(({ c, other }) => h('li', {}, other ? jump(other) : null, h('span', { class: 'sub' }, ` ${c.name} → ${c.fk}`))))] : null,
      inn.length ? [h('h4', {}, '이 테이블을 가리키는 테이블'), h('ul', { class: 'mtlist' }, inn.map(({ c, other }) => h('li', {}, jump(other), h('span', { class: 'sub' }, ` ${other.name}.${c.name}`))))] : null,
      uses.length ? [h('h4', {}, '읽고 쓰는 구성요소'), h('div', { class: 'chips' }, uses.map((c) => h('button', { type: 'button', class: 'pill mjump', title: '시스템 구성도에서 보기', onclick: () => pick(c.id, 'dev') }, c.name)))] : null,
      t.files.length ? [h('h4', {}, '정의한 곳'), h('div', { class: 'chips' }, t.files.map((x) => h('code', { class: 'mfile' }, x)))] : null)
  }

  // 기능별 플로우차트 (세로): 시작 → 단계 → 결과. 갈림길은 단계 아래 마름모로 옆으로 빠지고, 단계 오른쪽에 그 일을 맡은 구성요소 (누르면 계층 구조도에서 고름)
  function flowChart(fl, mm, pick) {
    const { h } = HF
    const comp = (id) => mm.dev.layers.flatMap((l) => l.components).find((c) => c.id === id)
    const arrow = () => h('div', { class: 'fc-arrow', 'aria-hidden': 'true' })
    const parts = [h('div', { class: 'fc-term' }, h('b', {}, '시작'), fl.trigger || '—')]
    fl.steps.forEach((st, i) => {
      parts.push(arrow())
      const c = comp(st.comp)
      parts.push(h('div', { class: 'fc-row' },
        h('div', { class: 'fc-step' }, h('span', { class: 'fc-no' }, i + 1), h('div', {}, h('b', {}, st.title), st.detail ? h('span', { class: 'sub' }, st.detail) : null)),
        c ? h('button', { type: 'button', class: 'pill mjump fc-comp', title: '시스템 구성도에서 보기', onclick: () => pick(c.id, 'dev') }, c.name) : h('span', { class: 'fc-comp' })))
      if (st.branch) {
        const [cond, then] = st.branch.split(/\s*(?:→|->)\s*/)
        parts.push(h('div', { class: 'fc-branch' }, h('span', { class: 'fc-dia', 'aria-hidden': 'true' }), h('span', {}, cond), then ? [h('span', { class: 'fc-to', 'aria-hidden': 'true' }, '→'), h('span', { class: 'fc-alt' }, then)] : null))
      }
    })
    parts.push(arrow())
    parts.push(h('div', { class: 'fc-term end' }, h('b', {}, '결과'), (fl.outputs || []).join(' · ') || '—'))
    return h('div', { class: 'fc', role: 'group', 'aria-label': '플로우차트' }, parts)
  }

  // 고른 기능·구성요소는 오른쪽 패널에 (Tasks 옆 칸과 같은 패널·같은 폭). 패널은 하나라 다른 프로젝트에서 고르면 그쪽 것은 놓는다
  function renderMapSide(pid, mm, ui, pick) {
    const box = $('map-detail')
    if (!box) return
    if (ui.sel) for (const [k, u] of Object.entries(pst.mapUi)) if (Number(k) !== pid) u.sel = null
    pst.mapSec = pst.maps[pid]?.security?.check || null
    const d = !ui.sel ? null : ui.tab === 'erd' ? erdDetail(pid, mm, ui, pick) : mm ? mapDetail(mm, ui, pick) : null
    if (!d) {
      if (pst.mapSideFor === pid || pst.mapSideFor == null) { box.hidden = true; document.body.classList.remove('mpanel'); pst.mapSideFor = null }
      return
    }
    pst.mapSideFor = pid
    box.hidden = false
    document.body.classList.add('mpanel')
    box.replaceChildren(panelHandle(), d)
  }
  function closeMapSide() {
    const pid = pst.mapSideFor
    if (pid != null && pst.mapUi[pid]) pst.mapUi[pid].sel = null
    pst.mapSideFor = null
    const box = $('map-detail')
    if (box) box.hidden = true
    document.body.classList.remove('mpanel')
    if (pid != null && pst.mapHost[pid]?.isConnected && pst.maps[pid]) pst.mapHost[pid].replaceChildren(mapView(pid, pst.maps[pid]))
  }
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !e.defaultPrevented && pst.mapSideFor != null && !$('view-para').hidden && !$('map-detail')?.hidden && !document.getElementById('ask')?.open) closeMapSide()
  })

  const mdot = (st) => HF.h('span', { class: `mdot s-${st || 'none'}`, title: MST[st] || '' })
  const mnew = (mm, id) => ((mm.new || []).includes(id) ? HF.h('span', { class: 'mnew' }, '새로') : null)

  // 기능 지도 (영역 블록): 기능 묶음마다 색이 다른 영역, 그 안에 기능 타일. 타일 모양이 상태(끝남 채움·하는 중 파랑·남은 일 점선·멈춤 회색·기록 없음 옅은 점선).
  // 기능이 많은 영역은 넓게 (12칸 격자에서 기능 수로 폭을 정하고 빈 곳을 채운다). 위에는 전체 진행 막대, 상태를 누르면 그 상태만 도드라진다
  const ZONE_TINTS = 8
  const zoneSpan = (n) => (n >= 7 ? 8 : n >= 5 ? 6 : n >= 3 ? 4 : 3)
  // 줄마다 12칸을 채우게 폭을 늘린다 (차례는 그대로, 줄 끝이 비지 않게 남는 칸을 기능이 많은 영역부터 나눠 줌)
  function zoneSpans(counts) {
    const spans = counts.map(zoneSpan)
    const rows = []
    let row = []
    let sum = 0
    spans.forEach((w, i) => {
      if (sum + w > 12 && row.length) { rows.push(row); row = []; sum = 0 }
      row.push(i)
      sum += w
    })
    if (row.length) rows.push(row)
    for (const r of rows) {
      let left = 12 - r.reduce((a, i) => a + spans[i], 0)
      const byMany = [...r].sort((a, b) => counts[b] - counts[a])
      for (let k = 0; left > 0; k = (k + 1) % byMany.length, left--) spans[byMany[k]]++
    }
    return spans
  }
  function planView(mm, ui, pick) {
    const { h } = HF
    const selComp = mm.dev.layers.flatMap((l) => l.components).find((c) => c.id === ui.sel)
    const flows = mm.plan.groups.flatMap((g) => g.features.filter((f) => f.flow).map((f) => ({ ...f, group: g.name })))
    const all = mm.plan.groups.flatMap((g) => g.features)
    const count = (k) => all.filter((f) => (mm.status[f.id] || 'none') === k).length
    const order = ['done', 'doing', 'todo', 'stopped', 'none']
    const filt = ui.filter && count(ui.filter) ? ui.filter : null
    const summary = h('div', { class: 'msummary' },
      h('b', { class: 'mstotal' }, `기능 ${all.length}`),
      h('div', { class: 'msbar', role: 'img', 'aria-label': order.map((k) => `${MST[k]} ${count(k)}`).join(', ') },
        order.filter((k) => count(k)).map((k) => h('span', { class: `s-${k}`, style: `flex:${count(k)}` }))),
      h('div', { class: 'mschips' }, order.filter((k) => count(k)).map((k) => h('button', {
        type: 'button', class: `mschip${filt === k ? ' on' : ''}`, 'aria-pressed': filt === k ? 'true' : 'false',
        title: filt === k ? '모두 보기' : `${MST[k]}만 도드라지게`, onclick: () => pick(null, null, { filter: filt === k ? null : k }),
      }, mdot(k), MST[k], h('b', {}, String(count(k)))))))
    const spans = zoneSpans(mm.plan.groups.map((g) => g.features.length))
    const zones = h('div', { class: 'mzones' }, mm.plan.groups.map((g, gi) => {
      const sts = g.features.map((f) => mm.status[f.id] || 'none')
      const done = sts.filter((x) => x === 'done').length
      return h('section', { class: `mzone z${gi % ZONE_TINTS}`, style: `grid-column: span ${spans[gi]}` },
        h('div', { class: 'mzhead' },
          h('b', {}, g.name), mnew(mm, g.id),
          h('span', { class: 'mzcount' }, `${done}/${g.features.length}`)),
        g.desc ? h('p', { class: 'mzdesc' }, g.desc) : null,
        h('div', { class: 'mtiles' }, g.features.map((f) => {
          const st = mm.status[f.id] || 'none'
          const cls = ['mtile', `s-${st}`]
          if (ui.sel === f.id) cls.push('sel')
          if (selComp?.features.includes(f.id)) cls.push('rel')
          if (filt && st !== filt) cls.push('dim')
          return h('button', { type: 'button', class: cls.join(' '), title: [f.desc, MST[st]].filter(Boolean).join(' · '), onclick: () => pick(f.id) },
            h('span', { class: 'mtname' }, mdot(st), h('span', {}, f.name)),
            h('span', { class: 'mtmeta' }, f.tasks.length ? `작업 ${f.tasks.length}` : '작업 기록 없음', mnew(mm, f.id)))
        })))
    }))
    return h('div', { class: 'mplan' },
      h('div', { class: 'mrow' },
        mm.plan.summary ? h('p', { class: 'msum grow' }, mm.plan.summary) : h('span', { class: 'grow' }),
        flows.length ? h('button', { class: 'btn ghost sm', type: 'button', 'aria-pressed': ui.all ? 'true' : 'false', onclick: () => pick(null, null, { all: !ui.all }) }, ui.all ? '모아 보기 닫기' : `플로우차트 모아 보기 ${flows.length}`) : null),
      summary,
      zones,
      ui.all ? h('div', { class: 'mflows' }, flows.map((f) => h('section', { class: 'mflow' },
        h('div', { class: 'mdhead' }, mdot(mm.status[f.id]), h('b', {}, f.name), h('span', { class: 'sub' }, f.group), f.desc ? h('span', { class: 'sub' }, `· ${f.desc}`) : null),
        flowChart(f.flow, mm, pick)))) : null)
  }


  function devView(mm, ui, pick, chk) {
    const { h } = HF
    const draw = sysSvg(mm, ui, (id) => pick(id), chk)
    const pan = pannable(draw, ui, 'sysV')
    return h('div', { class: 'mdevbox' },
      mm.dev.summary ? h('p', { class: 'msum' }, mm.dev.summary) : null,
      h('div', { class: 'erdbar' },
        mm.dev.stack?.length ? h('div', { class: 'chips grow' }, mm.dev.stack.map((s) => h('span', { class: 'pill' }, s))) : h('span', { class: 'grow' }),
        h('span', { class: 'sub' }, `구성요소 ${draw.items}개 · 연결 ${draw.links}개`),
        pan.controls),
      draw.legacy ? h('p', { class: 'sub' }, '배치 영역(어디서 도는지)을 넣기 전에 그린 그림이라 층을 영역처럼 보여 줘요. [다시 그리기]를 누르면 실제 배치 영역과 사람·바깥 시스템까지 그려요.') : null,
      pan.wrap,
      sysLegend())
  }

  // 연결선: 아래층으로 가면 위 상자의 아래 가운데 → 아래 상자의 위 가운데, 같은 층이면 옆으로. 고른 상자의 선만 진하게·이름 표시
  function drawLinks(wrap, svg, links, sel) {
    if (!wrap.isConnected) return
    const base = wrap.getBoundingClientRect()
    const ox = wrap.scrollLeft - base.left
    const oy = wrap.scrollTop - base.top
    svg.setAttribute('width', wrap.scrollWidth)
    svg.setAttribute('height', wrap.scrollHeight)
    const NS = 'http://www.w3.org/2000/svg'
    const el = (tag, attrs) => { const e = document.createElementNS(NS, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); return e }
    svg.replaceChildren()
    const defs = el('defs', {})
    for (const [id, cls] of [['ma', 'mah'], ['mao', 'mah on']]) {
      const mk = el('marker', { id, viewBox: '0 0 10 10', refX: '9', refY: '5', markerWidth: '7', markerHeight: '7', orient: 'auto-start-reverse' })
      mk.appendChild(el('path', { d: 'M0 0L10 5L0 10z', class: cls }))
      defs.appendChild(mk)
    }
    svg.appendChild(defs)
    const box = (id) => { const n = wrap.querySelector(`[data-id="${CSS.escape(id)}"]`); if (!n) return null; const r = n.getBoundingClientRect(); return { l: r.left + ox, r: r.right + ox, t: r.top + oy, b: r.bottom + oy, cx: (r.left + r.right) / 2 + ox, cy: (r.top + r.bottom) / 2 + oy } }
    const showAll = !sel && links.length <= 8
    const labels = []
    for (const k of links) {
      const a = box(k.from)
      const b = box(k.to)
      if (!a || !b) continue
      let d
      let mx
      let my
      if (b.t >= a.b - 2 || a.t >= b.b - 2) {
        const down = b.t >= a.b - 2
        const [sx, sy, ex, ey] = down ? [a.cx, a.b, b.cx, b.t] : [a.cx, a.t, b.cx, b.b]
        const k2 = (ey - sy) / 2
        d = `M${sx} ${sy} C${sx} ${sy + k2} ${ex} ${ey - k2} ${ex} ${ey}`
        mx = (sx + ex) / 2
        my = (sy + ey) / 2
      } else {
        // 같은 층: 두 상자의 아래 가운데를 층 사이 빈칸으로 휘어 잇는다 (상자 사이 좁은 틈에 이름이 끼지 않게)
        const y = Math.max(a.b, b.b)
        d = `M${a.cx} ${a.b} C${a.cx} ${y + 30} ${b.cx} ${y + 30} ${b.cx} ${b.b}`
        mx = (a.cx + b.cx) / 2
        my = y + 18
      }
      const on = sel && (k.from === sel || k.to === sel)
      svg.appendChild(el('path', { d, class: `ml${on ? ' on' : sel ? ' dim' : ''}`, 'marker-end': `url(#${on ? 'mao' : 'ma'})` }))
      if (k.label && (on || showAll)) labels.push([mx, my, k.label, on])
    }
    // 상자 자리도 피할 곳으로 (이름표가 상자 테두리에 걸리지 않게)
    const placed = [...wrap.querySelectorAll('.mcomp')].map((n) => { const r = n.getBoundingClientRect(); return { x: r.left + ox, y: r.top + oy, width: r.width, height: r.height } })
    for (const [x, y0, t, on] of labels) {
      const g = el('g', { class: `mlab${on ? ' on' : ''}` })
      const tx = el('text', { x, y: y0 + 4, 'text-anchor': 'middle' })
      tx.textContent = t
      g.appendChild(tx)
      svg.appendChild(g)
      let bb = tx.getBBox()
      // 앞서 놓은 이름표와 겹치면 위·아래로 번갈아 옮겨 본다
      const hit = (r) => placed.some((q) => r.x < q.x + q.width + 6 && q.x < r.x + r.width + 6 && r.y < q.y + q.height + 4 && q.y < r.y + r.height + 4)
      const step = bb.height + 6
      const xstep = Math.max(bb.width, 70) + 24
      const spots = [[0, 0], [0, -1], [0, 1], [1, 0], [-1, 0], [1, -1], [-1, -1], [1, 1], [-1, 1]]
      const put = ([kx, ky]) => { tx.setAttribute('x', x + kx * xstep); tx.setAttribute('y', y0 + 4 + ky * step) }
      put(spots.find((sp) => { put(sp); return !hit(tx.getBBox()) }) || [0, 0])
      bb = tx.getBBox()
      placed.push(bb)
      g.insertBefore(el('rect', { x: bb.x - 5, y: bb.y - 2, width: bb.width + 10, height: bb.height + 4, rx: 5 }), tx)
    }
  }

  function mapDetail(mm, ui, pick) {
    const { h } = HF
    if (!ui.sel) return null
    const feats = mm.plan.groups.flatMap((g) => g.features.map((f) => ({ ...f, group: g.name })))
    const comps = mm.dev.layers.flatMap((l) => l.components.map((c) => ({ ...c, layer: l.name })))
    const f = feats.find((x) => x.id === ui.sel)
    const c = comps.find((x) => x.id === ui.sel)
    const it = f || c
    if (!it) return null
    const name = (id) => feats.find((x) => x.id === id)?.name || comps.find((x) => x.id === id)?.name || id
    const taskRows = it.tasks.length ? h('ul', { class: 'mtlist' }, it.tasks.map((t) => {
      const info = mm.tasks[t] || {}
      return h('li', {}, h('span', { class: `pill t-${info.col || 'done'}` }, TCOL[info.col] || '—'), h('a', { href: `#tasks-${t}` }, `#${t}`), ` ${info.text || ''}`)
    })) : h('p', { class: 'sub' }, '연결된 작업이 없어요 (코드에만 있거나 기록 전에 만든 것).')
    const files = it.files.length ? h('div', { class: 'chips' }, it.files.map((p) => h('code', { class: 'mfile' }, p))) : null
    const rel = f
      ? comps.filter((x) => x.features.includes(f.id))
      : c.features.map((id) => feats.find((x) => x.id === id)).filter(Boolean)
    const links = c ? mm.dev.links.filter((k) => k.from === c.id || k.to === c.id) : []
    const secOf = (id) => (pst.mapSec?.findings || []).filter((x) => x.comp === id)
    return h('div', { class: 'mdetail' },
      h('div', { class: 'mdhead' }, mdot(mm.status[it.id]), h('b', {}, it.name), h('span', { class: 'sub' }, f ? `기능 · ${f.group}` : `구성요소 · ${c.layer}${c.tech ? ` · ${c.tech}` : ''}`), h('span', { class: 'sub' }, MST[mm.status[it.id]] || ''),
        h('button', { class: 'btn ghost sm bclose', type: 'button', 'aria-label': '닫기', onclick: () => closeMapSide() }, '닫기')),
      it.desc ? h('p', {}, it.desc) : null,
      f ? [h('h4', {}, '흐름'), f.flow ? flowChart(f.flow, mm, pick) : h('p', { class: 'sub' }, '플로우차트가 없어요 (아직 코드가 없는 기능이거나, 플로우차트를 넣기 전에 그린 그림이에요. [다시 그리기]를 누르면 생겨요).')] : null,
      h('h4', {}, '작업'), taskRows,
      files ? [h('h4', {}, '파일'), files] : null,
      rel.length ? [h('h4', {}, f ? '맡은 구성요소' : '맡은 기능'), h('div', { class: 'chips' }, rel.map((x) => h('button', { type: 'button', class: 'pill mjump', onclick: () => pick(x.id, f ? 'dev' : 'plan') }, x.name)))] : null,
      c && secOf(c.id).length ? [h('h4', {}, '보안 점검'), h('ul', { class: 'mtlist' }, secOf(c.id).map((x) => h('li', {}, h('span', { class: `pill sevp sev-${x.severity}` }, SEV[x.severity] || x.severity), x.title)))] : null,
      links.length ? [h('h4', {}, '연결'), h('ul', { class: 'mtlist' }, links.map((k) => h('li', {}, k.from === c.id ? `→ ${name(k.to)}` : `← ${name(k.from)}`, k.label ? h('span', { class: 'sub' }, ` ${k.label}`) : null)))] : null)
  }

  function projectRow(p, areas) {
    const { h } = HF
    const tasks = p.tasks || []
    const todo = tasks.filter((t) => t.status === 'todo').length
    const sessions = new Set(tasks.map((t) => t.sid)).size
    const body = { id: p.id, name: p.name, done_when: p.done_when, area_id: p.area_id, status: p.status }
    const open = pst.open.has(p.id)
    const row = h('div', { class: `prow${open ? ' open' : ''}` },
      h('div', { class: 'phead' },
        h('button', { class: 'pname', type: 'button', 'aria-expanded': open ? 'true' : 'false', onclick: () => { open ? pst.open.delete(p.id) : pst.open.add(p.id); HF.changed('para', null); renderPara() } }, HF.icon(open ? 'down' : 'right', 12), ` ${p.name}`),
        h('span', { class: 'sub' }, `#${p.id}`),
        h('select', { 'aria-label': '영역', onchange: (e) => post('/api/project', { ...body, area_id: Number(e.target.value) || null }) },
          h('option', { value: '' }, '영역 없음'), areas.filter((a) => !a.archived_at || a.id === p.area_id).map((a) => h('option', { value: a.id, selected: a.id === p.area_id }, a.name))),
        h('select', { 'aria-label': '상태', onchange: async (e) => {
          const v = e.target.value
          if (v === 'done' && todo && !(await HF.ask({ title: `"${p.name}" 을 끝낼까요?`, body: `남은 일 ${todo}건은 반려(비고: 프로젝트 끝남)로 정리돼요. 다른 프로젝트로 옮길 일이 있으면 취소하고, 작업 목록을 펼쳐 프로젝트 칸을 바꾸세요.`, ok: '끝내기' }))) { e.target.value = p.status; return }
          post('/api/project', { ...body, status: v })
        } }, Object.entries(PST).map(([k, v]) => h('option', { value: k, selected: k === p.status }, v))),
        h('span', { class: 'sub' }, `${p.start || ''}${p.end ? ` ~ ${p.end}` : ''}`),
        h('span', { class: 'sub' }, `남은 일 ${todo}, 세션 ${sessions}개`),
        h('span', { class: 'pacts' },
          h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => {
            const r = await HF.ask({ title: '프로젝트 고치기', ok: '저장', fields: [{ label: '이름', value: p.name }, { label: '완료 조건 (한 줄)', value: p.done_when }] })
            if (!r) return
            post('/api/project', { ...body, name: r[0], done_when: r[1] })
          } }, '고치기'),
          h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { if (await HF.ask({ title: `"${p.name}" 을 숨길까요?`, body: '그 작업이 화면에서 빠지고, 에이전트는 계속 기록합니다.', ok: '숨기기' })) post('/api/project', { id: p.id, hidden: true }) } }, '숨기기'),
          h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { if (await HF.ask({ title: `"${p.name}" 을 지울까요?`, body: '작업과 남긴 정리는 프로젝트 없음으로 남습니다.', ok: '지우기', danger: true })) post('/api/project', { id: p.id, delete: true }) } }, '지우기'))),
      h('p', { class: 'pdone' }, h('span', { class: 'sub' }, '완료 조건 '), p.done_when),
      open ? h('div', { class: 'pbody' },
        h('h3', {}, '구조도'),
        mapBox(p.id),
        h('h3', {}, '프로젝트 흐름'),
        (() => { const host = h('div', {}, pst.flows?.[p.id] ? flowGraph(p.id, pst.flows[p.id]) : h('p', { class: 'sub' }, '불러오는 중…')); projectFlow(p.id, host); return host })(),
        h('h3', {}, '커밋 기록'),
        (() => { const host = h('div', {}); host.replaceChildren(pst.commits?.[p.id] ? commitsView(p.id, pst.commits[p.id], host) : h('p', { class: 'sub' }, '불러오는 중…')); projectCommits(p.id, host); return host })(),
        h('h3', {}, `작업 ${tasks.length}개`),
        tasks.length ? taskList(tasks, { edit: 'status', onChange: () => { HF.changed('para', null); para.tick() }, lead: null }) : h('p', { class: 'sub' }, '아직 이 프로젝트로 기록한 작업이 없어요.')) : null)
    return row
  }

  function renderPara() {
    const { h } = HF
    const d = pst.data
    if (!d) return
    const visible = d.projects.filter((p) => !p.hidden_at)
    const live = visible.filter((p) => p.status !== 'done')
    const areasLive = d.areas.filter((a) => !a.archived_at)
    const doneIds = new Set(visible.filter((p) => p.status === 'done').map((p) => p.id))
    const loose = d.resources.filter((r) => !doneIds.has(r.project_id))
    const counts = { a: areasLive.length, p: live.length, x: doneIds.size + d.areas.filter((a) => a.archived_at).length + loose.length }
    // 프로젝트 · 영역 · 보관 (자료 칸은 두지 않는다: 세션 대화·실행 기록이 다 자료라서. 보관할 때 남긴 정리는 보관의 그 프로젝트에 붙는다)
    const TABS = { p: '프로젝트', a: '영역', x: '보관' }
    $('para-tabs').replaceChildren(...Object.entries(TABS).map(([k, v]) => h('button', { type: 'button', role: 'tab', class: `art-tab${pst.tab === k ? ' on' : ''}`, 'aria-selected': pst.tab === k ? 'true' : 'false', onclick: () => { pst.tab = k; store.set('paratab', k); HF.changed('para', null); renderPara() } }, `${v} ${counts[k]}`)))
    let body
    if (pst.tab === 'p') {
      const f = { name: h('input', { id: 'pnew-name', 'aria-label': '이름', placeholder: '프로젝트 이름' }), done: h('input', { id: 'pnew-done', 'aria-label': '완료 조건', placeholder: '완료 조건 (한 줄)' }), folder: h('input', { id: 'pnew-folder', 'aria-label': '코드 폴더', placeholder: '코드 폴더 (선택, 예: ~/dev/이름)' }) }
      const area = h('select', { id: 'pnew-area', 'aria-label': '영역' }, h('option', { value: '' }, '영역 없음'), areasLive.map((a) => h('option', { value: a.id }, a.name)))
      const hidden = d.projects.filter((p) => p.hidden_at)
      body = h('div', { class: 'pgroup' },
        h('form', { class: 'pform', onsubmit: async (e) => { e.preventDefault(); if (await post('/api/project', { name: f.name.value, done_when: f.done.value, folder: f.folder.value, area_id: Number(area.value) || null })) clearIds('pnew-name', 'pnew-done', 'pnew-folder') } },
          f.name, f.done, f.folder, area, h('button', { class: 'btn', type: 'submit' }, '만들기')),
        ['active', 'pending'].map((k) => {
          const list = live.filter((p) => p.status === k)
          return list.length ? h('section', {}, h('h3', {}, `${PST[k]} ${list.length}`), list.map((p) => projectRow(p, d.areas))) : null
        }),
        live.length ? null : h('p', { class: 'sub' }, '진행 중인 프로젝트가 없어요. 끝나는 때와 완료 조건이 있는 일을 프로젝트로 만들어요.'),
        hidden.length ? h('details', { class: 'tgroup', 'data-k': 'hidden' }, h('summary', {}, `숨긴 프로젝트 ${hidden.length}`),
          hidden.map((p) => h('div', { class: 'trow' }, h('span', { class: 'grow' }, p.name), h('button', { class: 'btn ghost sm', type: 'button', onclick: () => post('/api/project', { id: p.id, hidden: false }) }, '다시 보이기')))) : null)
    } else if (pst.tab === 'a') {
      const name = h('input', { id: 'anew-name', 'aria-label': '영역 이름', placeholder: '영역 이름' })
      const keep = h('input', { id: 'anew-keep', 'aria-label': '유지할 상태', placeholder: '유지할 상태 (한 줄, 선택)' })
      body = h('div', { class: 'pgroup' },
        h('form', { class: 'pform', onsubmit: async (e) => { e.preventDefault(); if (await post('/api/area', { name: name.value, keep: keep.value })) clearIds('anew-name', 'anew-keep') } }, name, keep, h('button', { class: 'btn', type: 'submit' }, '만들기')),
        areasLive.length ? areasLive.map((a) => h('div', { class: 'trow' },
          h('div', { class: 'grow' }, h('b', {}, a.name), a.keep ? h('span', { class: 'sub' }, `  ${a.keep}`) : null,
            h('div', { class: 'chips' }, d.projects.filter((p) => p.area_id === a.id && p.status !== 'done' && !p.hidden_at).map((p) => h('span', { class: 'pill' }, p.name)))),
          h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { const r = await HF.ask({ title: '영역 고치기', ok: '저장', fields: [{ label: '영역 이름', value: a.name }, { label: '유지할 상태', value: a.keep || '' }] }); if (r) post('/api/area', { id: a.id, name: r[0], keep: r[1] }) } }, '고치기'),
          h('button', { class: 'btn ghost sm', type: 'button', onclick: () => post('/api/area', { id: a.id, archive: true }) }, '보관'),
          h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { if (await HF.ask({ title: `"${a.name}" 영역을 지울까요?`, ok: '지우기', danger: true })) post('/api/area', { id: a.id, delete: true }) } }, '지우기'))) : h('p', { class: 'sub' }, '영역은 끝나지 않고 계속 지킬 책임이에요. 예: 건강, 회사 백엔드'))
    } else {
      const doneP = visible.filter((p) => p.status === 'done')
      const archived = d.areas.filter((a) => a.archived_at)
      // 보관할 때 남긴 정리 한 장: 그 프로젝트 아래에, 프로젝트가 없거나 아직 진행 중인 프로젝트의 것은 "따로 남긴 정리" 로
      const note = (r, where) => h('details', { class: 'res', 'data-k': `res-${r.id}` },
        h('summary', {}, h('b', {}, r.title), h('span', { class: 'sub' }, `  ${r.summary || ''}${where && r.project ? `, ${r.project}` : ''}${where && r.area ? `, ${r.area}` : ''}`)),
        HF.md(r.body || ''),
        h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { if (await HF.ask({ title: `"${r.title}" 정리를 지울까요?`, ok: '지우기', danger: true })) post('/api/resource', { id: r.id }) } }, '지우기'))
      body = h('div', { class: 'pgroup' },
        h('h3', {}, `끝난 프로젝트 ${doneP.length}`),
        doneP.map((p) => { const notes = d.resources.filter((r) => r.project_id === p.id); return notes.length ? h('div', { class: 'parch' }, projectRow(p, d.areas), h('div', { class: 'parch-notes' }, notes.map((r) => note(r, false)))) : projectRow(p, d.areas) }),
        loose.length ? h('details', { class: 'tgroup', 'data-k': 'loose' }, h('summary', {}, `따로 남긴 정리 ${loose.length}`), loose.map((r) => note(r, true))) : null,
        h('h3', {}, `보관한 영역 ${archived.length}`), archived.map((a) => h('div', { class: 'trow' }, h('span', { class: 'grow' }, a.name),
          h('button', { class: 'btn ghost sm', type: 'button', onclick: () => post('/api/area', { id: a.id, archive: false }) }, '되살리기'),
          h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { if (await HF.ask({ title: `"${a.name}" 영역을 지울까요?`, ok: '지우기', danger: true })) post('/api/area', { id: a.id, delete: true }) } }, '지우기'))))
    }
    HF.keep($('para-body'), () => $('para-body').replaceChildren(body))
    // 패널의 프로젝트가 접혔거나 다른 칸으로 가서 그림이 화면에 없으면 패널을 닫는다
    if (pst.mapSideFor != null && !pst.mapHost[pst.mapSideFor]?.isConnected) closeMapSide()
  }

  const para = {
    async tick(projectId) {
      if (projectId && !pst.open.has(projectId)) { pst.open.add(projectId); pst.tab = 'p' }
      await Promise.all([loadProjects(), loadAssignments()])
      let d
      try { d = await HF.api('/api/para') } catch { return }
      pst.data = d
      // 끝난 프로젝트로 바로 왔으면(#para-<id>) 그 프로젝트가 있는 보관 칸에서 펼친다
      if (projectId && d.projects.some((p) => p.id === projectId && p.status === 'done')) pst.tab = 'x'
      if (HF.changed('para', [d, pst.tab, [...pst.open], pst.flowSel])) renderPara()
    },
  }

  // ── Tasks 칸반 ──
  // 칸: 남은 일 · 하는 중 · 확인 대기 · 멈춤 · 끝남. 칸은 서버(/api/board)가 정한다.
  // 카드를 끌어 다른 칸에 놓으면 상태가 바뀐다. 하는 중에 놓으면 맡기기, 확인 대기 카드는 승인·돌려보내기·그만두기.

  const COLS = [
    { k: 'todo', name: '남은 일', hint: '아직 아무도 잡지 않은 일', empty: '남은 일이 없어요.' },
    { k: 'doing', name: '하는 중', hint: '열린 세션이 하고 있거나, 맡겨서 도는 일', empty: '지금 하는 일이 없어요.' },
    { k: 'review', name: '확인 대기', hint: '맡긴 일이 끝나 내 확인을 기다려요', empty: '확인할 일이 없어요.' },
    { k: 'stopped', name: '멈춤', hint: '끝내지 못하고 멈춘 일', empty: '멈춘 일이 없어요.' },
    { k: 'done', name: '끝남', hint: '', empty: '' },
  ]
  const COLNAME = Object.fromEntries(COLS.map((c) => [c.k, c.name]))
  const DONE_MAX = 60
  const bst = { data: null, sel: null, q: store.get('boardq', ''), project: store.get('boardproj', ''), days: Number(store.get('boarddays', '7')) || 7, drag: null, qInput: null, open: {} }

  const pad2 = (n) => String(n).padStart(2, '0')
  function day(iso) {
    const d = iso ? new Date(iso) : null
    if (!d || Number.isNaN(d.getTime())) return ''
    return d.toDateString() === new Date().toDateString() ? `오늘 ${pad2(d.getHours())}:${pad2(d.getMinutes())}` : `${d.getMonth() + 1}/${d.getDate()}`
  }
  const sessName = (t) => short(t.title || t.name || (t.sid || '').slice(0, 8), 26)

  // ── 진행: 세션에 요청한 일·맡긴 일·세션이 하는 일이 어디서 어떻게 도는지 ──
  const EVK = { start: '시작', user: '요청', command: '명령', cmdout: '명령 결과', text: 'Claude', tool: '도구', tool_result: '결과', result: '마지막 답', fleet: '실행기', stderr: '오류' }
  const hm = (iso) => { const d = iso ? new Date(iso) : null; return d && !Number.isNaN(d.getTime()) ? `${pad2(d.getHours())}:${pad2(d.getMinutes())}` : '' }
  function eventList(events) {
    const { h } = HF
    if (!events?.length) return h('p', { class: 'sub' }, '아직 활동이 없어요.')
    return h('ol', { class: 'events act' }, events.map((e) => h('li', { class: `ev ${e.kind}${e.ok === false ? ' bad' : ''}` },
      h('span', { class: 'kind' }, EVK[e.kind] || e.kind, e.at ? h('small', {}, hm(e.at)) : null), h('span', { class: 'etext' }, e.text))))
  }
  const asgOf = (t) => (t.asg_id ? { id: t.asg_id, state: t.asg_state, task_id: t.id, questions: t.asg_questions } : null)

  // ── 남은 일 형식: 제목 2 다섯 개 아래에 적는 마크다운 ──
  const BRIEF_TEMPLATE = '## 왜\n\n\n## 할 일\n1. \n\n## 완료 조건\n- [ ] \n\n## 지금 상태\n시작 안 함\n\n## 참고\n'
  const CHECK = /^(\s*[-*+]\s+\[)( |x|X)(\].*)$/
  // 완료 조건 체크 진행 {done, total}. 체크리스트가 없으면 null
  function briefProgress(b) {
    if (!b) return null
    const sec = b.split(/^##\s+/m).find((x) => x.startsWith('완료 조건'))
    const marks = (sec ?? b).split('\n').map((l) => l.match(CHECK)).filter(Boolean)
    return marks.length ? { done: marks.filter((m) => m[2] !== ' ').length, total: marks.length } : null
  }
  // n 번째 체크 칸을 뒤집는다 (코드 블록 안은 세지 않는다)
  function toggleCheck(text, n) {
    let i = -1, fence = false
    return text.split('\n').map((l) => {
      if (/^```/.test(l)) fence = !fence
      const m = !fence && l.match(CHECK)
      if (!m) return l
      i += 1
      return i === n ? `${m[1]}${m[2] === ' ' ? 'x' : ' '}${m[3]}` : l
    }).join('\n')
  }
  async function saveBrief(t, brief) {
    try {
      await HF.api('/api/task', { id: t.id, brief })
      HF.changed('board', null)
      await tasks.tick(bst.sel)
      return true
    } catch (e) { HF.toast(e.message); return false }
  }
  async function editBrief(t) {
    const r = await HF.ask({
      title: `#${t.id} 자세히 적기`,
      body: '다섯 제목(## 왜 · ## 할 일 · ## 완료 조건 · ## 지금 상태 · ## 참고) 아래에 적어요. 완료 조건은 "- [ ] " 로 쓰면 체크할 수 있어요. 모두 지우면 형식도 지워져요.',
      ok: '저장', wide: true,
      fields: [{ label: t.text, value: t.brief || BRIEF_TEMPLATE, multiline: true, rows: 18 }],
    })
    if (r && (await saveBrief(t, r[0]))) HF.toast('저장했어요')
  }
  // 옆 칸의 남은 일 형식: 마크다운으로 보이고, 체크 칸은 눌러서 바로 고친다
  function briefBox(t) {
    const { h } = HF
    if (!t.brief) {
      return h('div', { class: 'bbrief empty' },
        h('p', { class: 'sub' }, '아직 자세한 내용이 없어요. 왜 · 할 일 · 완료 조건 · 지금 상태 · 참고를 적어 두면 세션에 요청하거나 맡길 때 함께 보내요.'),
        h('button', { class: 'btn ghost sm', type: 'button', onclick: () => editBrief(t) }, '자세히 적기'))
    }
    const view = HF.md(t.brief)
    view.querySelectorAll('input.chk').forEach((box, n) => {
      box.disabled = false
      box.addEventListener('change', () => saveBrief(t, toggleCheck(t.brief, n)))
    })
    const pr = briefProgress(t.brief)
    return h('div', { class: 'bbrief' },
      h('div', { class: 'bbhead' }, h('h3', {}, '자세한 내용'), pr ? h('span', { class: `bprog${pr.done === pr.total ? ' full' : ''}` }, `완료 조건 ${pr.done}/${pr.total}`) : null,
        h('button', { class: 'btn ghost sm', type: 'button', onclick: () => editBrief(t) }, '고치기')),
      view)
  }

  // ── 세션에 요청: 고른 세션이 이어서 한다 (claude --bg --resume) ──
  // 이름 바꾸기: Claude Code 의 세션 이름 하나를 앱·터미널 제목·/resume 목록이 같이 쓴다.
  // 끝난 세션은 앱에서 바꾸고, 열린 세션은 밖에서 바꿀 수 없어 그 창에서 /rename 하도록 안내한다 (바꾸면 앱에도 바로 보임)
  async function renameSession(sid, cur, live, after, shell = false) {
    if (live) {
      await HF.ask({ title: '열린 세션의 이름 바꾸기', body: `열린 세션은 밖에서 이름을 바꿀 수 없어요.\n그 세션 창(Ghostty 등)에서 아래처럼 치면 터미널 제목과 이 앱의 이름이 함께 바뀌어요.\n\n/rename 새 이름\n\n지금 이름: ${cur || '없음'}`, ok: '확인' })
      return
    }
    const r = await HF.ask(shell
      ? { title: '터미널 이름 바꾸기', body: '이 앱에서 보이는 이름만 바꿔요 (셸에는 아무것도 치지 않아요).', ok: '바꾸기', fields: [{ label: '이름', value: cur }] }
      : { title: '세션 이름 바꾸기', body: 'Claude Code 의 세션 이름을 바꿔요 (/rename 과 같아요). 다음에 이 세션을 열면 터미널 제목과 /resume 목록에도 이 이름이 보여요.', ok: '바꾸기', fields: [{ label: '이름', value: cur }] })
    if (!r) return
    try { const q = await HF.api('/api/title', { sid, title: r[0] }); HF.toast(`이름을 "${q.title}" 로 바꿨어요`); after?.() } catch (e) { HF.toast(e.message) }
  }

  // 모델·effort: 앱이 세션을 띄울 때 고른다. 비우면 그대로 (세션이 쓰던 것, 새 세션은 Claude Code 기본)
  const MODELS = [['', '그대로'], ['opus', 'Opus'], ['sonnet', 'Sonnet'], ['haiku', 'Haiku'], ['fable', 'Fable']]
  const EFFORTS = [['', '그대로'], ['low', 'low (가볍게)'], ['medium', 'medium'], ['high', 'high'], ['xhigh', 'xhigh'], ['max', 'max (가장 깊게)']]
  const optList = (list) => list.map(([value, label]) => ({ value, label }))
  const modelLine = (d) => (d?.model ? `${d.model_name || modelName(d.model)}${d.effort ? ` · ${d.effort}` : ''}` : '')

  async function requestTask(t) {
    let pv
    try { pv = await HF.api(`/api/request/preview?task_id=${t.id}`) } catch (e) { HF.toast(e.message); return false }
    if (pv.active) { HF.toast('맡겨서 도는 중이에요. 맡긴 일을 그만둔 뒤 요청하세요'); return false }
    const WHY = { left: '이 일을 남긴 세션', project: '같은 프로젝트', live: '같은 폴더에서 열려 있음' }
    const HOW = { term: '앱 터미널에 입력', outside: '앱 밖에서 열림, 옮겨서', closed: '앱 터미널로 이어 열기' }
    const opts = pv.sessions.map((x) => ({ value: x.sid, label: `${short(x.title || x.sid.slice(0, 8), 26)} (${WHY[x.why] || x.why}, ${HOW[x.place] || (x.live ? '열려 있음' : '이어서')})` }))
    if (pv.fresh.ok) opts.push({ value: '', label: `새 세션: ${tilde(pv.fresh.folder, st.graph?.home)} (앱 터미널에 새로)` })
    if (!opts.length) { HF.toast(pv.fresh.error || '요청할 세션이 없어요'); return false }
    const r = await HF.ask({
      title: '이 일을 세션에 요청할까요?',
      body: `#${t.id} ${t.text}\n고른 세션이 앱 터미널에서 이 일을 이어서 하고, 끝나면 스스로 작업을 완료로 기록해요. 자세한 내용(남은 일 형식)도 함께 보내요. 일하는 모습을 그 세션에서 보며 묻고 답할 수 있어요.\n모델·effort 는 새로 여는 세션에만 써요 (비우면 그 세션이 쓰던 것, 새 세션은 기본값).`,
      ok: '요청하기',
      fields: [
        { label: '어느 세션에', options: opts, value: opts[0].value },
        { label: '덧붙일 말 (선택)', value: '', multiline: true, placeholder: '예: 표 2 도 같이 봐 줘' },
        { label: '모델', options: optList(MODELS), value: '' },
        { label: 'effort', options: optList(EFFORTS), value: '' },
      ],
    })
    if (!r) return false
    try {
      const body = { task_id: t.id, sid: r[0] || null, message: r[1], model: r[2] || undefined, effort: r[3] || undefined }
      let q = await HF.api('/api/request', body)
      // 앱 밖(Ghostty 등)에서 열린 세션: 그 창에는 입력할 수 없어 앱 터미널로 옮긴 뒤 요청할지 묻는다
      if (q.need === 'outside') {
        if (!q.movable) { HF.toast(`${q.app || '다른 앱'}에서 열린 세션이라 옮길 수 없어요. 그 앱에서 닫은 뒤 다시 요청하세요`); return false }
        if (!(await HF.ask({ title: '앱 터미널로 옮겨서 요청할까요?', body: `이 세션은 ${q.app || '앱 밖'}에서 열려 있어 그 창에는 입력할 수 없어요. 그 세션을 끝내고 같은 대화를 앱 터미널에서 이어 연 뒤 요청해요 (대화는 그대로예요).`, ok: '옮기고 요청' }))) return false
        q = await HF.api('/api/request', { ...body, outside: 'move' })
      }
      const where = { term: '앱 터미널의 그 세션에 입력했어요', move: '앱 터미널로 옮겨 이어 열고 요청했어요', continue: '앱 터미널로 이어 열고 요청했어요', new: '앱 터미널에 새 세션을 열고 요청했어요' }[q.kind] || '요청했어요'
      HF.toast(`${where}. 오른쪽 패널의 [대화로 이동]으로 볼 수 있어요`)
      HF.changed('board', null)
      HF.go(`#task-${t.id}`)
      return true
    } catch (e) { HF.toast(e.message); return false }
  }

  // 이 카드를 그 칸에 놓을 수 있나. 안 되면 까닭, 되면 ''
  function whyNot(t, to) {
    if (to === t.col) return ''
    if (to === 'review') return '확인 대기는 맡긴 일이 끝나면 저절로 와요'
    if (t.col === 'review') return to === 'stopped' ? '확인 대기는 승인(끝남), 돌려보내기(하는 중), 그만두기(남은 일)로만 옮겨요' : ''
    if (t.asg_state === 'running') return to === 'todo' ? '' : '맡겨서 도는 일은 남은 일로 옮겨 그만두거나, 끝날 때까지 기다려요'
    if (t.col === 'done' && to === 'doing') return '끝난 일은 먼저 남은 일로 되돌린 뒤 맡겨요'
    if (t.col === 'doing' && to === 'doing') return ''
    return ''
  }

  async function setStatus(t, status, note) {
    try {
      await HF.api('/api/task', { id: t.id, status, note: note || undefined })
      HF.toast(`#${t.id} 을 ${status === 'rejected' ? '반려' : status === 'done' ? '완료' : status === 'stopped' ? '멈춤' : '남은 일'}로 옮겼어요`)
      return true
    } catch (e) { HF.toast(e.message); return false }
  }

  // 카드를 칸으로 옮긴다 (끌어 놓기와 옆 칸의 버튼이 같이 쓴다)
  async function moveTask(t, to) {
    if (to === t.col) return
    const why = whyNot(t, to)
    if (why) { HF.toast(why); return }
    const asg = asgOf(t)
    if (asg) {
      await decideAssign(asg, { todo: 'cancel', doing: 'return', done: 'approve' }[to])
    } else if (to === 'doing') {
      const r = await HF.ask({
        title: '어떻게 넘길까요?', body: `#${t.id} ${t.text}`, ok: '다음',
        fields: [{ label: '방법', options: [
          { value: 'request', label: '세션에 요청: 고른 세션이 이어서 하고 스스로 기록' },
          { value: 'assign', label: '맡기기: 뒤에서 돌리고 결과를 내가 확인·승인' },
        ], value: 'request' }],
      })
      if (r) await (r[0] === 'request' ? requestTask(t) : assignTask(t, { stay: true }))
    } else if (to === 'todo') {
      await setStatus(t, 'todo')
    } else if (to === 'stopped') {
      const r = await HF.ask({ title: '멈춤으로 옮길까요?', body: `#${t.id} ${t.text}`, ok: '옮기기', fields: [{ label: '멈춘 이유 (선택)', value: '', placeholder: '예: 디자인 시안을 받아야 함' }] })
      if (r) await setStatus(t, 'stopped', r[0])
    } else if (to === 'done') {
      const r = await HF.ask({
        title: '끝남으로 옮길까요?', body: `#${t.id} ${t.text}`, ok: '옮기기',
        fields: [
          { label: '어떻게 끝났나요', options: [{ value: 'done', label: '완료: 다 했음' }, { value: 'rejected', label: '반려: 하지 않기로 함' }], value: 'done' },
          { label: '비고 (선택)', value: '', placeholder: '완료면 결과, 반려면 이유' },
        ],
      })
      if (r) await setStatus(t, r[0], r[1])
    }
    HF.changed('board', null)
    await tasks.tick(bst.sel)
  }

  // 끌어 놓기 (포인터로 직접. 웹뷰의 파일 끌어 놓기와 섞이지 않게 HTML 끌어 놓기는 쓰지 않는다)
  function draggable(el, t) {
    el.addEventListener('pointerdown', (e) => {
      if (e.button !== 0 || e.target.closest('a, button, select, input')) return
      const sx = e.clientX, sy = e.clientY
      let ghost = null, over = null, ox = 0, oy = 0
      bst.press = Date.now() // 누르고 있는 동안은 보드를 다시 그리지 않는다 (누른 카드가 바뀌어 클릭이 사라지지 않게)
      const end = () => {
        el.removeEventListener('pointermove', move)
        el.removeEventListener('pointerup', up)
        el.removeEventListener('pointercancel', cancel)
        bst.press = 0
        if (!ghost) return
        ghost.remove()
        el.classList.remove('lifted')
        document.body.classList.remove('dragging')
        for (const c of document.querySelectorAll('.bcol')) c.classList.remove('over', 'nodrop')
        bst.drag = null
      }
      const move = (ev) => {
        if (!ghost) {
          if (Math.hypot(ev.clientX - sx, ev.clientY - sy) < 6) return
          const r = el.getBoundingClientRect()
          ox = sx - r.left; oy = sy - r.top
          ghost = el.cloneNode(true)
          ghost.classList.add('ghost')
          ghost.style.width = `${r.width}px`
          document.body.append(ghost)
          el.classList.add('lifted')
          document.body.classList.add('dragging')
          bst.drag = t
          for (const c of document.querySelectorAll('.bcol')) c.classList.toggle('nodrop', c.dataset.col !== t.col && !!whyNot(t, c.dataset.col))
        }
        ghost.style.transform = `translate(${ev.clientX - ox}px, ${ev.clientY - oy}px) rotate(1.5deg)`
        const col = document.elementFromPoint(ev.clientX, ev.clientY)?.closest('.bcol') || null
        if (col !== over) { over?.classList.remove('over'); over = col; if (over && over.dataset.col !== t.col) over.classList.add('over') }
      }
      const up = () => {
        const dragged = !!ghost
        const to = over?.dataset.col
        end()
        if (!dragged) { openTask(t.id); return }
        if (to && to !== t.col) moveTask(t, to)
        else { HF.changed('board', null); renderBoard() }
      }
      const cancel = () => { end(); HF.changed('board', null); renderBoard() }
      el.setPointerCapture(e.pointerId)
      el.addEventListener('pointermove', move)
      el.addEventListener('pointerup', up)
      el.addEventListener('pointercancel', cancel)
    })
  }

  const openTask = (id) => HF.go(`#task-${id}`)
  // 카드를 누르고 있는 중 (3초가 넘으면 놓친 것으로 본다)
  const pressing = () => bst.press && Date.now() - bst.press < 3000

  function bcard(t) {
    const { h } = HF
    const a = asgOf(t)
    let state = null
    if (a?.state === 'running') state = h('span', { class: 'pill asg-running' }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), '맡김: 도는 중')
    else if (a?.state === 'review') state = h('span', { class: `pill asg-review${asgQs(a).length ? ' asg-ask' : ''}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), asgText(a))
    else if (t.col === 'doing' && t.req_live) state = h('span', { class: 'pill g-work' }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), '세션에 요청함')
    else if (t.col === 'doing') state = h('span', { class: 'pill g-work' }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), '세션에서 하는 중')
    const pr = briefProgress(t.brief)
    const note = (t.col === 'done' || t.col === 'stopped') && t.note ? h('p', { class: 'bnote' }, t.note) : null
    const el = h('article', {
      class: `bcard c-${t.col} s-${t.status}${bst.sel === t.id ? ' sel' : ''}`,
      tabindex: 0,
      role: 'button',
      'data-id': t.id,
      'aria-label': `#${t.id} ${t.text}, ${COLNAME[t.col]}`,
      onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); openTask(t.id) } },
    },
      h('p', { class: 'btext' }, t.text),
      state,
      note,
      h('div', { class: 'bmeta' },
        h('span', { class: 'bid' }, `#${t.id}`),
        t.tag ? h('span', { class: 'btag' }, t.tag) : null,
        t.status === 'rejected' ? h('span', { class: 'btag rej' }, '반려') : null,
        pr ? h('span', { class: `bprog${pr.done === pr.total ? ' full' : ''}`, title: '완료 조건' }, HF.icon('checkbox', 12), ` ${pr.done}/${pr.total}`) : null,
        t.project ? h('span', { class: 'bproj', title: t.project }, short(t.project, 16)) : null),
      h('div', { class: 'bfoot' },
        h('span', { class: `bsess${t.live ? ' live' : ''}`, title: t.live ? '열려 있는 세션' : '끝난 세션' }, sessName(t)),
        h('span', {}, day(t.col === 'done' || t.col === 'stopped' ? t.updated_at : t.created_at))))
    draggable(el, t)
    return el
  }

  function boardBar(all) {
    const { h } = HF
    const counts = {}
    for (const t of all) counts[t.project_id || 0] = (counts[t.project_id || 0] || 0) + 1
    const names = Object.fromEntries(st.projects.map((p) => [p.id, p.name]))
    if (bst.project && bst.project !== '0' && !names[bst.project]) bst.project = ''
    if (!bst.qInput) {
      bst.qInput = h('input', { id: 'board-q', type: 'search', 'aria-label': '작업 찾기', placeholder: '낱말이나 #번호로 찾기', value: bst.q,
        oninput: (e) => { bst.q = e.target.value; store.set('boardq', bst.q); HF.changed('board', null); renderBoard() } })
    }
    if (!HF.changed('board-bar', [counts, names, bst.project, bst.days])) return
    $('board-bar').replaceChildren(
      h('select', { id: 'board-proj', 'aria-label': '프로젝트로 보기', onchange: (e) => { bst.project = e.target.value; store.set('boardproj', bst.project); HF.changed('board', null); renderBoard() } },
        h('option', { value: '' }, `모든 프로젝트 ${all.length}`),
        Object.keys(counts).filter((k) => k !== '0' && names[k]).map((k) => h('option', { value: k, selected: bst.project === k }, `${names[k]} ${counts[k]}`)),
        counts[0] ? h('option', { value: '0', selected: bst.project === '0' }, `프로젝트 없음 ${counts[0]}`) : null),
      bst.qInput,
      h('select', { id: 'board-days', 'aria-label': '끝남 칸에 보일 기간', onchange: (e) => { bst.days = Number(e.target.value); store.set('boarddays', String(bst.days)); HF.changed('board', null); tasks.tick(bst.sel) } },
        [[1, '끝남: 오늘까지'], [7, '끝남: 최근 7일'], [30, '끝남: 최근 30일']].map(([v, l]) => h('option', { value: v, selected: bst.days === v }, l))))
  }

  function renderBoard() {
    const { h } = HF
    const d = bst.data
    if (!d || bst.drag || pressing()) return
    const all = d.tasks
    boardBar(all)
    const words = bst.q.toLowerCase().split(/\s+/).filter(Boolean)
    const shown = all.filter((t) => (bst.project === '' || String(t.project_id || 0) === bst.project)
      && words.every((w) => `#${t.id} ${t.text} ${t.project || ''} ${t.title || ''} ${t.tag || ''} ${t.note || ''}`.toLowerCase().includes(w)))
    const by = Object.fromEntries(COLS.map((c) => [c.k, []]))
    for (const t of shown) by[t.col]?.push(t)
    const daysText = bst.days === 1 ? '오늘' : `최근 ${bst.days}일`
    const tsum = $('tasks-sum')
    if (tsum) tsum.textContent = COLS.filter((c) => c.k !== 'done').map((c) => `${c.name} ${by[c.k].length}`).join(' · ') + ` · ${daysText} 끝남 ${by.done.length}`
    $('board').replaceChildren(...COLS.map((c) => {
      const list = by[c.k]
      const cut2 = c.k === 'done' ? list.slice(0, DONE_MAX) : list
      const open = !!bst.open[c.k]
      return h('section', { class: `bcol c-${c.k}${open ? ' open' : ''}`, 'data-col': c.k, 'aria-label': `${c.name} ${list.length}건` },
        h('header', { class: 'bhead' },
          h('h2', {}, c.name),
          h('span', { class: `bcount${c.k === 'review' && list.length ? ' hot' : ''}` }, String(list.length))),
        h('p', { class: 'bhint' }, c.k === 'done' ? `${daysText} 완료·반려` : c.hint),
        h('div', { class: `bcards${open ? ' scroll' : ''}` },
          cut2.length ? cut2.map(bcard) : h('p', { class: 'bempty' }, c.k === 'done' ? `${daysText} 끝낸 일이 없어요.` : c.empty),
          list.length > cut2.length && open ? h('p', { class: 'bempty' }, `최근 ${DONE_MAX}개만 보여요.`) : null),
        h('div', { class: 'bmorebar', hidden: true },
          h('button', { class: 'btn quiet sm bmore', type: 'button', 'aria-expanded': String(open), onclick: () => { bst.open[c.k] = !open; renderBoard() } })))
    }))
    renderTaskDetail(all)
    requestAnimationFrame(fitBoard)
  }

  // 보드를 창 높이에 맞춘다: 칸에 다 들어가지 않는 카드는 숨기고 [더보기 N], 누르면 그 칸만 (스크롤 막대 없이) 스크롤
  function fitBoard() {
    const board = $('board')
    if (!board || !board.offsetParent) return
    let hgt = Math.max(360, Math.floor(window.innerHeight - board.getBoundingClientRect().top - 18))
    board.style.height = `${hgt}px`
    // 보드 아래의 여백·안쪽 띄움까지 넣어 Tasks 화면이 창을 넘지 않게: 넘친 만큼 줄인다 (왼쪽 메뉴가 긴 것은 셈하지 않는다)
    const view = $('view-tasks')
    const pad = view?.parentElement ? parseFloat(getComputedStyle(view.parentElement).paddingBottom) || 0 : 0
    const over = view ? Math.ceil(view.getBoundingClientRect().bottom + pad - window.innerHeight) : 0
    if (over > 0) { hgt = Math.max(360, hgt - over); board.style.height = `${hgt}px` }
    for (const col of board.querySelectorAll('.bcol')) {
      const box = col.querySelector('.bcards')
      const bar = col.querySelector('.bmorebar')
      const btn = bar?.querySelector('button')
      if (!box || !bar || !btn) continue
      const cards = [...box.querySelectorAll('.bcard')]
      for (const c of cards) c.hidden = false
      if (bst.open[col.dataset.col]) { bar.hidden = false; btn.textContent = '접기'; continue }
      // 막대 없이 다 들어가는지 보고, 넘치면 막대를 놓고 그만큼 다시 잰다
      const over = () => cards.findIndex((c) => c.offsetTop + c.offsetHeight > box.clientHeight)
      bar.hidden = true
      let at = over()
      if (at < 0) continue
      bar.hidden = false
      at = over()
      if (at < 0) at = cards.length
      for (const c of cards.slice(at)) c.hidden = true
      btn.textContent = `더보기 ${cards.length - at}`
      if (at >= cards.length) bar.hidden = true
    }
  }
  window.addEventListener('resize', () => requestAnimationFrame(fitBoard))

  // ── 사이드 패널 폭: 왼쪽 가장자리를 끌어 바꾼다 (두 번 누르면 처음 폭, 화살표 키로도) ──
  const PANEL_W = 440
  const panelMax = () => Math.max(360, window.innerWidth - 260)
  function setPanelWidth(w, save) {
    const v = Math.round(Math.min(panelMax(), Math.max(340, w)))
    document.documentElement.style.setProperty('--bw', `${v}px`)
    bst.handle?.setAttribute('aria-valuenow', String(v))
    if (save) store.set('boardw', String(v))
    return v
  }
  setPanelWidth(Number(store.get('boardw', String(PANEL_W))) || PANEL_W, false)
  function panelHandle() {
    if (bst.handle) return bst.handle
    const el = HF.h('div', { class: 'bresize', role: 'separator', 'aria-orientation': 'vertical', 'aria-label': '패널 폭 (끌거나 화살표 키, 두 번 누르면 처음 폭)', tabindex: 0, 'aria-valuemin': 340, title: '끌어서 폭 바꾸기 · 두 번 누르면 처음 폭' })
    el.addEventListener('pointerdown', (e) => {
      if (e.button !== 0) return
      e.preventDefault()
      el.setPointerCapture(e.pointerId)
      document.body.classList.add('resizing')
      const move = (ev) => setPanelWidth(window.innerWidth - ev.clientX, false)
      const up = (ev) => {
        el.removeEventListener('pointermove', move)
        el.removeEventListener('pointerup', up)
        el.removeEventListener('pointercancel', up)
        document.body.classList.remove('resizing')
        setPanelWidth(window.innerWidth - ev.clientX, true)
      }
      el.addEventListener('pointermove', move)
      el.addEventListener('pointerup', up)
      el.addEventListener('pointercancel', up)
    })
    el.addEventListener('dblclick', () => setPanelWidth(PANEL_W, true))
    el.addEventListener('keydown', (e) => {
      const cur = parseInt(getComputedStyle(document.documentElement).getPropertyValue('--bw'), 10) || PANEL_W
      if (e.key === 'ArrowLeft') { e.preventDefault(); setPanelWidth(cur + 40, true) }
      else if (e.key === 'ArrowRight') { e.preventDefault(); setPanelWidth(cur - 40, true) }
    })
    bst.handle = el
    setPanelWidth(Number(store.get('boardw', String(PANEL_W))) || PANEL_W, false)
    return el
  }
  window.addEventListener('resize', () => { if (bst.handle) setPanelWidth(parseInt(getComputedStyle(document.documentElement).getPropertyValue('--bw'), 10) || PANEL_W, false) })

  // 옆 칸: 고른 카드의 자세한 내용과 옮기기 버튼 (끌어 놓기를 못 쓸 때도 같은 일을 한다)
  function renderTaskDetail(all) {
    const { h } = HF
    const box = $('board-detail')
    const t = bst.sel ? all.find((x) => x.id === bst.sel) : null
    document.body.classList.toggle('bpanel', !!bst.sel)
    if (!bst.sel) { box.hidden = true; return }
    box.hidden = false
    const close = h('button', { class: 'btn ghost sm bclose', type: 'button', 'aria-label': '닫기', onclick: () => HF.go('#tasks') }, '닫기')
    if (!t) {
      box.replaceChildren(panelHandle(), h('div', { class: 'dhead' }, h('h2', {}, `작업 #${bst.sel}`), close),
        h('p', { class: 'sub' }, '이 작업은 지금 보드에 없어요. 끝난 지 오래됐거나 숨긴 프로젝트의 일일 수 있어요.'))
      return
    }
    let details = [], flow = null
    try { details = JSON.parse(t.details || '[]') } catch { /* 빈 것으로 */ }
    try { flow = t.flow ? JSON.parse(t.flow) : null } catch { /* 없음 */ }
    const a = asgOf(t)
    const mv = (to, label, cls = 'btn ghost') => h('button', { class: cls, type: 'button', onclick: () => moveTask(t, to) }, label)
    let acts
    const takeBtn = a ? h('button', { class: 'btn ghost', type: 'button', title: '이 맡긴 일의 대화를 앱 터미널에서 열어 직접 묻고 답해요', onclick: () => takeoverAssign({ id: a.id, task_id: t.id, state: a.state, wt: a.wt }) }, '앱 터미널에서 이어 하기') : null
    if (a?.state === 'review' && asgQs(a).length) acts = [h('a', { class: 'btn linkbtn', href: `#assign-${a.id}` }, '답하기'), mv('done', '승인'), mv('todo', '그만두기'), takeBtn]
    else if (a?.state === 'review') acts = [mv('done', '승인', 'btn'), mv('doing', '돌려보내기'), mv('todo', '그만두기'), h('a', { class: 'btn ghost linkbtn', href: `#assign-${a.id}` }, '바뀐 내용 보기'), takeBtn]
    else if (a?.state === 'running') acts = [h('a', { class: 'btn ghost linkbtn', href: `#assign-${a.id}` }, '맡긴 일 보기'), mv('todo', '멈추고 그만두기'), takeBtn]
    else if (t.col === 'done') acts = [mv('todo', '남은 일로 되돌리기')]
    else {
      acts = [
        h('button', { class: 'btn', type: 'button', onclick: async () => { if (await requestTask(t)) { HF.changed('board', null); tasks.tick(bst.sel) } } }, t.req_live ? '세션에 다시 요청' : '세션에 요청'),
        t.col !== 'doing' ? h('button', { class: 'btn ghost', type: 'button', onclick: async () => { if (await assignTask(t, { stay: true })) { HF.changed('board', null); tasks.tick(bst.sel) } } }, '맡기기') : null,
        mv('done', '끝남으로'),
        t.col !== 'stopped' ? mv('stopped', '멈춤으로') : null,
        t.col !== 'todo' ? mv('todo', '남은 일로') : null,
      ]
    }
    const row = (k, v) => (v ? h('div', {}, h('dt', {}, k), h('dd', {}, v)) : null)
    const NOTE = { done: '결과', stopped: '멈춘 이유', rejected: '반려 이유' }
    // 대화로 이동: 요청한 세션 → 이 일을 남긴 세션 (대화 내용은 세션 화면에서 본다)
    const conv = t.req_sid || t.sid
    const goConv = conv ? h('a', { class: 'btn ghost linkbtn', href: `#session-${conv}` }, '대화로 이동') : null
    const proj = st.projects.length
      ? h('select', { 'aria-label': '프로젝트', onchange: async (e) => { try { await HF.api('/api/task', { id: t.id, project: Number(e.target.value) }); HF.changed('board', null); tasks.tick(bst.sel) } catch (err) { HF.toast(err.message) } } },
          h('option', { value: 0 }, '프로젝트 없음'),
          st.projects.filter((p) => p.status !== 'done' || p.id === t.project_id).map((p) => h('option', { value: p.id, selected: p.id === t.project_id }, p.name)))
      : null
    box.replaceChildren(...[
      panelHandle(),
      h('div', { class: 'dhead' }, h('span', { class: 'sub' }, `작업 #${t.id}`), close),
      h('h2', { class: 'btitle' }, t.text),
      h('div', { class: 'chips' },
        h('span', { class: `pill bc-${t.col}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), COLNAME[t.col]),
        t.tag ? h('span', { class: 'pill' }, t.tag) : null,
        t.status !== 'todo' ? h('span', { class: 'pill' }, TASK[t.status] || t.status) : null),
      h('div', { class: 'acts' }, acts, goConv),
      t.req_id && (t.status === 'todo' || t.status === 'stopped') ? h('p', { class: 'reqinfo' },
        h('b', {}, t.req_live ? '요청한 세션 ' : '요청했던 세션 '),
        `${t.req_title || (t.req_sid ? t.req_sid.slice(0, 8) : '새 세션')}${t.req_live ? ' (도는 중)' : ' (끝남)'}`) : null,
      briefBox(t),
      h('dl', { class: 'bmetas' },
        h('div', {}, h('dt', {}, '프로젝트'), h('dd', {}, proj || t.project || '없음')),
        row('세션', `${sessName(t)}${t.live ? ' (열려 있음)' : ''}`),
        row('만든 때', day(t.created_at)),
        row('바뀐 때', day(t.updated_at)),
        row('기록한 쪽', t.source === 'human' ? '사람' : '에이전트')),
      a?.state === 'review' ? h('p', { class: 'aresult' }, h('b', {}, '맡긴 일 결과 '), t.asg_result || '결과 한 줄을 받지 못했어요. [바뀐 내용 보기]에서 확인하세요.') : null,
      a?.state === 'review' && asgQs(a).length ? h('div', { class: 'aask' }, h('h4', {}, '답이 필요해요'), h('ol', {}, asgQs(a).map((q) => h('li', {}, q))), h('p', { class: 'sub' }, '[답하기] 에서 답하면 같은 대화로 이어서 해요.')) : null,
      t.note && t.status !== 'todo' ? h('p', { class: 'aresult' }, h('b', {}, `${NOTE[t.status] || '비고'} `), t.note) : null,
      details.length && (!t.brief || t.status === 'done') ? HF.block(t.status === 'done' ? '한 일' : '할 일', h('ul', { class: 'adone' }, details.map((x) => h('li', {}, x)))) : null,
      flow ? HF.block('흐름도', flowView(flow)) : null,
    ].filter(Boolean))
  }

  const tasks = {
    async tick(selId) {
      await Promise.all([loadProjects(), loadAssignments()])
      let d
      try { d = await HF.api(`/api/board?days=${bst.days}`) } catch { return }
      bst.data = d
      if (bst.drag || pressing()) return
      if (HF.changed('board', [d, st.projects, selId])) { bst.sel = selId || null; renderBoard() } else requestAnimationFrame(fitBoard)
    },
  }

  document.addEventListener('keydown', (e) => {
    // Tasks 화면이 보일 때만 (다른 화면에서 창·찾기를 닫는 Esc 가 Tasks 로 끌고 가지 않게)
    if (e.key === 'Escape' && !e.defaultPrevented && bst.sel && !$('view-tasks').hidden && !$('board-detail').hidden && !document.getElementById('ask')?.open) HF.go('#tasks')
  })

  // ── Sessions: 세션 대화를 보고 이어서 말한다 ──
  // 열린 세션에는 세션 간 메시지로(전달용 작은 Claude 가 몇 초 걸려 보냄), 끝난 세션은 같은 번호로 뒤에서 다시 띄워 이어서.
  // 쓰다 만 말: 앱을 다시 켜거나(설치) 화면을 새로 고쳐도 남게 이 브라우저에 세션별로 적어 둔다 (보내면 지운다, 7일 지나면 버린다)
  const DRAFTS = 'hfdrafts'
  const draftAt = {}
  const loadDrafts = () => {
    try {
      const o = JSON.parse(localStorage.getItem(DRAFTS) || '{}')
      const out = {}
      for (const [k, v] of Object.entries(o)) if (v?.t && Date.now() - v.at < 7 * 864e5) { out[k] = v.t; draftAt[k] = v.at }
      return out
    } catch { return {} }
  }
  let draftT = null
  const saveDrafts = () => {
    clearTimeout(draftT)
    draftT = null
    const o = {}
    for (const [k, t] of Object.entries(sst.drafts)) if (t) o[k] = { t, at: draftAt[k] || Date.now() }
    try { localStorage.setItem(DRAFTS, JSON.stringify(o)) } catch { /* 못 적어도 됨 */ }
  }
  const setDraft = (sid, t) => {
    if (!sid) return
    sst.drafts[sid] = t
    draftAt[sid] = Date.now()
    if (!draftT) draftT = setTimeout(saveDrafts, 400)
  }
  window.addEventListener('pagehide', () => { if (draftT) saveDrafts() })
  const sst = { list: [], q: store.get('sessq', ''), closedOpen: store.get('sclosed', '') === '1', sid: null, data: null, sig: '', pending: {}, drafts: loadDrafts(), stick: true, el: null, cmds: null, cmdsFor: null, ac: { items: [], i: 0 }, key: '', rerender: () => renderChat(), refresh: () => sessions.tick(sst.sid) }
  const GL = { work: ['g-work', '작업 중'], wait: ['g-wait', '입력 대기'], idle: ['g-idle', '쉬는 중'], inner: ['g-inner', '도우미 답 기다림'], closed: ['', '끝남'] }
  // 세션의 칸: 일하는 중인데 도우미(다른 세션)에게 맡긴 부탁의 답을 기다리는 중이면 따로 (사람이 답할 것은 아님)
  const gOf = (x) => (!x?.live ? 'closed' : x.group === 'work' && x.waiting_on ? 'inner' : x.group)
  // 상태 글: 도우미 답 기다림 (그림 그리기) · 부탁 처리 중 (○○ 세션)
  const innerText = (x) => [
    gOf(x) === 'inner' ? `도우미 답 기다림 (${x.waiting_on.role})` : x?.live && x.waiting_on ? `도우미에게 맡김 (${x.waiting_on.role})` : null,
    x?.live && x.serving ? `부탁 처리 중 (${short(x.serving.owner || '', 20)})` : null,
  ].filter(Boolean)
  // 왼쪽 세션 목록의 LLM 표시: "Claude Opus 5.5" / "Codex GPT-5.5"
  // 에이전트 이름: 긴 이름(머리 칩·안내)과 짧은 이름표(목록)
  const AGENT = { claude: { name: 'Claude Code', tag: 'Claude' }, codex: { name: 'Codex', tag: 'GPT' }, agy: { name: 'Antigravity', tag: 'Gemini' } }
  // 세션 목록의 에이전트 표시: Claude · GPT · Gemini 만 (모델 이름은 마우스를 올리면)
  const agentTag = (x) => {
    if (x?.agent === 'shell') return HF.h('span', { class: 'stag ag-shell', title: '셸만 연 앱 터미널 (Claude Code 없이)' }, '터미널')
    const a = AGENT[x?.agent] || AGENT.claude
    return HF.h('span', { class: `stag ag-${x?.agent in AGENT ? x.agent : 'claude'}`, title: `${a.name}${x?.model ? ` · ${modelLine(x)}` : ''}` }, a.tag)
  }
  // 앱 밖의 터미널(Ghostty·Terminal 등)에서 열린 세션: 목록에 따로 표시 (앱 터미널·앱 세션·뒤에서 도는 세션은 아님)
  const outside = (x) => !!(x?.live && !x.term && x.kind !== 'app' && x.kind !== 'background' && x.app && x.app !== '앱 터미널')
  const whereTag = (x) => (outside(x) ? HF.h('span', { class: 'swhere', title: `앱 밖의 ${x.app}에서 열린 세션이에요. 앱에서는 대화로 보고, 말은 메시지로 보내요` }, HF.icon('external', 10), ` ${x.app}`) : null)
  const gpill2 = (g) => { const [c, l] = GL[g] || GL.closed; return HF.h('span', { class: `pill ${c}` }, HF.h('span', { class: 'pdot', 'aria-hidden': 'true' }), l) }
  const lastDir = (p) => (p || '').split('/').filter(Boolean).pop() || ''

  function renderSessList() {
    const { h } = HF
    if (!sst.qInput) {
      sst.qInput = h('input', { id: 'sess-q', type: 'search', 'aria-label': '세션 찾기', placeholder: '제목·폴더로 찾기 (⌘K 대화 내용까지)', value: sst.q,
        oninput: (e) => { sst.q = e.target.value; store.set('sessq', sst.q); renderSessList() } })
      // 맨 위: 목록 숨기기 아이콘(앱 메뉴의 숨기기와 같은 모양) + 새 세션
      $('sess-filter').replaceChildren(
        h('div', { class: 'sfrow' },
          h('button', { class: 'sidetog light', type: 'button', 'aria-label': '세션 목록 숨기기', title: '세션 목록 숨기기', 'aria-controls': 'sess-side', onclick: () => setList(false) }, panelIcon('close')),
          h('button', { class: 'btn ghost snew', type: 'button', onclick: newSession }, '+ 새 세션'),
          h('button', { class: 'btn ghost spreset', type: 'button', title: '세션 프리셋: 에이전트·모델·effort·권한 묶음', onclick: managePresets }, '프리셋')),
        sst.qInput)
    }
    const words = sst.q.toLowerCase().split(/\s+/).filter(Boolean)
    const list = sst.list.filter((x) => words.every((w) => `${x.title || ''} ${x.name || ''} ${x.cwd || ''} ${x.app || ''}`.toLowerCase().includes(w)))
    const item = (x, depth = 0) => h('a', { class: `sitem ag-${x.agent || 'claude'}${x.sid === sst.sid ? ' sel' : ''}${depth ? ' shelper' : ''}`, style: depth > 1 ? `--depth:${depth}` : null, href: `#session-${x.sid}`, 'aria-current': x.sid === sst.sid ? 'true' : null, oncontextmenu: (e) => sessMenu(e, x),
      // 여러 칸 보기에서 칸에 끌어다 놓기
      draggable: 'true', ondragstart: (e) => { e.dataTransfer.setData('text/x-hf-sid', x.sid); e.dataTransfer.effectAllowed = 'move' } },
      h('span', { class: `sdot g-${gOf(x)}`, 'aria-hidden': 'true' }),
      h('span', { class: 'sname' }, short(x.title || x.name || x.sid.slice(0, 8), 60)),
      h('span', { class: 'smeta' }, x.live ? agentTag(x) : null, x.workspace ? h('span', { class: 'tlabel', title: `원래 폴더: ${x.workspace.origin}` }, 'worktree') : null, x.live ? whereTag(x) : null, x.live
        ? [innerText(x).length ? innerText(x).join(' · ') : GL[x.group]?.[1], x.helper_of ? (x.helper_of.auto ? `하위 · ${x.helper_of.role} · ${x.helper_of.level}단계` : `도우미 · ${x.helper_of.role}`) : null, x.helpers ? (x.helpers_auto ? `하위 ${x.helpers}` : `도우미 ${x.helpers}`) : null, x.kind === 'app' ? '앱 세션' : outside(x) ? null : x.app || (x.kind === 'background' ? '뒤에서 도는 세션' : x.kind), lastDir(x.cwd)].filter(Boolean).join(' · ')
        : [day(x.last), lastDir(x.cwd)].filter(Boolean).join(' · ')))
    // 도우미 세션은 부탁하는 세션 바로 아래에 묶는다
    const live0 = list.filter((x) => x.live)
    const kids = {}
    for (const x of live0) if (x.helper_of && live0.some((o) => o.sid === x.helper_of.sid)) (kids[x.helper_of.sid] ||= []).push(x)
    const nested = new Set(Object.values(kids).flat().map((x) => x.sid))
    // 하위의 하위까지 단계별로 들여 쓴다 (계층은 4단계까지)
    const live = []
    const depthOf = new Map()
    const put = (x, d, seen) => { if (seen.has(x.sid)) return; seen.add(x.sid); live.push(x); depthOf.set(x.sid, d); for (const k of kids[x.sid] || []) put(k, d + 1, seen) }
    const seenS = new Set()
    for (const x of live0) if (!nested.has(x.sid)) put(x, 0, seenS)
    for (const x of live0) if (!seenS.has(x.sid)) put(x, 0, seenS)
    // 지금 도는 서브에이전트: 그 세션 바로 아래에 도우미처럼 └ 로 묶고 보라 테두리 (누르면 부모 세션으로)
    const subRows = (x) => (x.subagents || []).map((a) => h('a', { class: 'sitem ssub', href: `#session-${x.sid}`, title: `${short(x.title || x.name || '', 40)} 의 서브에이전트${a.type ? ` (${a.type})` : ''}. 누르면 그 세션으로` },
      h('span', { class: 'sdot g-sub', 'aria-hidden': 'true' }),
      h('span', { class: 'sname' }, short(a.desc || a.type || '서브에이전트', 60)),
      h('span', { class: 'smeta' }, h('span', { class: 'stag ag-sub' }, '서브에이전트'), [a.type, '도는 중'].filter(Boolean).join(' · '))))
    const closed = list.filter((x) => !x.live)
    // 최근 끝난 세션은 처음에 접어 둔다 (펼친 것은 기억). 찾는 중이면 펼쳐 보이고, 접혀 있어도 지금 고른 세션은 보인다
    const open = sst.closedOpen || words.length > 0
    const shown = open ? closed : closed.filter((x) => x.sid === sst.sid)
    HF.fill($('sess-list'),
      live.length ? h('p', { class: 'slabel' }, `열린 세션 ${live.length}`) : null, live.flatMap((x) => [item(x, depthOf.get(x.sid) || 0), ...subRows(x)]),
      closed.length ? h('button', { class: 'slabel stog', type: 'button', 'aria-expanded': String(open), disabled: words.length > 0 || null,
        title: open ? '최근 끝난 세션 접기' : '최근 끝난 세션 펼치기',
        onclick: () => { sst.closedOpen = !sst.closedOpen; store.set('sclosed', sst.closedOpen ? '1' : ''); renderSessList() } },
        h('span', { class: 'stog-arrow', 'aria-hidden': 'true' }, HF.icon(open ? 'down' : 'right', 11)), `최근 끝난 세션 ${closed.length}`) : null,
      shown.map(item),
      list.length ? null : h('p', { class: 'sub' }, sst.list.length ? '찾는 세션이 없어요.' : '대화 기록이 있는 세션이 없어요.'))
  }

  // ── 세션 우클릭 메뉴 (세션 목록, 현황 카드) ──
  // 밖의 터미널·뒤에서 도는 세션: [앱 터미널로 옮기기] (그 claude 를 끝내고 같은 세션을 앱 터미널에서 이어 엶). 끝난 세션: [앱 터미널로 이어 열기]
  // 닫을 수 있는 열린 세션(closable: 앱 세션, 앱 터미널, 밖의 터미널, 뒤에서 도는 세션): [세션 닫기]
  let ctx = null
  function closeMenu() {
    if (!ctx) return
    ctx.menu.remove()
    document.removeEventListener('mousedown', ctx.out, true)
    document.removeEventListener('keydown', ctx.key, true)
    window.removeEventListener('blur', closeMenu)
    window.removeEventListener('resize', closeMenu)
    ctx = null
  }
  // [터미널로 옮기기]: 앱 터미널을 닫고 같은 세션을 밖의 터미널 앱(설정 → 터미널로 옮기기에서 고름)에서 이어 연다
  let termApps = null
  async function loadTermApps() {
    if (!termApps) { try { termApps = (await HF.api('/api/terminal-apps')).apps || [] } catch { termApps = [] } }
    return termApps
  }
  const outTermApp = () => { try { return localStorage.getItem('hfoutterm') || 'default' } catch { return 'default' } }
  async function moveToTerminal(termId) {
    const apps = await loadTermApps()
    let app = outTermApp()
    if (!apps.some((a) => a.id === app)) app = 'default'
    const name = (apps.find((a) => a.id === app) || {}).name || '기본 터미널'
    if (!(await HF.ask({ title: '밖의 터미널로 옮길까요?', body: `앱 터미널을 닫고 같은 세션을 ${name}에서 이어 열어요. 하던 일이 있으면 멈춰요.\n옮길 앱은 설정 → 터미널로 옮기기에서 바꿔요.`, ok: '옮기기' }))) return
    HF.toast('옮기는 중… (몇 초)')
    try {
      const r = await HF.api('/api/session/to-terminal', { id: termId, app })
      HF.toast(`${r.app}에서 이어 열었어요`)
      HF.changed('sess-head', null)
      HF.changed('sess-list', null)
      if (multi()) gridTick(null)
      else sessions.tick(sst.sid)
    } catch (e) { HF.toast(e.message) }
  }

  function sessMenu(e, x) {
    const items = []
    if (x.live && x.term) items.push(['터미널로 옮기기', () => moveToTerminal(x.term)])
    if (x.live && x.movable) items.push(['앱 터미널로 옮기기', () => moveSession(x)])
    if (x.live && x.closable && !HF.device) items.push(['세션 닫기', () => closeSession(x)])
    if (!x.live && x.kind !== 'auto') items.push(['앱 터미널로 이어 열기', () => openClosedInTerm(x.sid)])
    if (x.kind !== 'auto' && !SOLO) items.push(['새 창으로 열기', () => openWindow(x.sid)])
    showMenu(e, x.title || x.name || '세션', items)
  }
  // 현황 카드 우클릭: 세션 목록과 같은 [세션 닫기]
  function cardMenu(e, n) {
    if (!n.closable) return
    const x = { sid: n.sessionId, title: n.title || n.label, kind: n.kind, app: n.app, group: grp(n.status) }
    showMenu(e, x.title || '세션', [['세션 닫기', () => closeSession(x)]])
  }
  function showMenu(e, label, items) {
    if (!items.length) return
    e.preventDefault()
    closeMenu()
    const { h } = HF
    // 항목: [글, 할 일, {danger, on}] · null 은 나눔 줄
    const menu = h('div', { class: 'ctxmenu', role: 'menu', 'aria-label': short(label, 40) },
      items.map((it) => (it ? h('button', { type: 'button', role: 'menuitem', class: [it[2]?.danger ? 'danger-text' : '', it[2]?.on ? 'on' : ''].filter(Boolean).join(' ') || null, onclick: () => { closeMenu(); it[1]() } }, it[2]?.on ? [HF.icon('check', 12), ` ${it[0]}`] : it[0]) : h('hr', { class: 'ctxsep' }))))
    document.body.append(menu)
    // 키보드로 연 메뉴(좌표 0)는 그 줄 아래에
    let { clientX: left, clientY: top } = e
    if (!left && !top) { const r = e.currentTarget.getBoundingClientRect(); left = r.left + 16; top = r.bottom - 4 }
    menu.style.left = `${Math.min(left, window.innerWidth - menu.offsetWidth - 8)}px`
    menu.style.top = `${Math.min(top, window.innerHeight - menu.offsetHeight - 8)}px`
    const out = (ev) => { if (!menu.contains(ev.target)) closeMenu() }
    const key = (ev) => {
      const btns = [...menu.querySelectorAll('button')]
      const i = btns.indexOf(document.activeElement)
      if (ev.key === 'Escape') { ev.preventDefault(); closeMenu() }
      else if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') { ev.preventDefault(); btns[(i + (ev.key === 'ArrowDown' ? 1 : -1) + btns.length) % btns.length]?.focus() }
      else if (ev.key === 'Tab') closeMenu()
    }
    ctx = { menu, out, key }
    document.addEventListener('mousedown', out, true)
    document.addEventListener('keydown', key, true)
    window.addEventListener('blur', closeMenu)
    window.addEventListener('resize', closeMenu)
    menu.querySelector('button')?.focus()
  }

  async function moveSession(x) {
    const where = x.kind === 'background' ? '뒤에서 도는' : `${x.app || '터미널'}에서 도는`
    const busy = x.group === 'work' || x.group === 'wait'
    const ok = await HF.ask({
      title: '이 세션을 앱 터미널로 옮길까요?',
      body: `${where} Claude Code 를 끝내고, 같은 세션을 앱 터미널에서 이어 열어요. 대화는 그대로 이어져요.${busy ? '\n지금 일하는 중(또는 답을 기다리는 중)이라 하던 일은 멈춰요.' : ''}${x.kind !== 'background' ? `\n${x.app || '그 터미널'} 창은 셸로 돌아가요. 창은 직접 닫아 주세요.` : ''}`,
      ok: '옮기기',
    })
    if (!ok) return
    HF.toast('옮기는 중… (몇 초)')
    try {
      const q = await HF.api('/api/session/move', { sid: x.sid })
      HF.toast('앱 터미널로 옮겼어요')
      HF.changed('sess-head', null)
      HF.changed('sess-list', null)
      if (sst.sid === q.sid) sessions.tick(q.sid)
      else HF.go(`#session-${q.sid}`)
    } catch (e) { HF.toast(e.message) }
  }

  // [세션 닫기]: 앱 세션·앱 터미널·밖의 터미널·뒤에서 도는 세션을 끝낸다 (/api/stop 은 실제로 끝날 때까지 보고 답한다)
  async function closeSession(x) {
    const app = x.kind === 'app' || x.app === '앱 터미널'
    const where = x.kind === 'app' ? '앱 세션' : x.app === '앱 터미널' ? '앱 터미널에서 도는 세션' : x.kind === 'background' ? '뒤에서 도는 세션' : `${x.app || '터미널'}에서 도는 세션`
    const busy = x.group === 'work' || x.group === 'wait'
    const ok = await HF.ask({
      title: '이 세션을 닫을까요?',
      body: `${where}을 끝내요. 대화는 남아서 다시 이어 열 수 있어요.${busy ? '\n지금 일하는 중(또는 답을 기다리는 중)이라 하던 일은 멈춰요.' : ''}${!app && x.kind !== 'background' ? `\n${x.app || '그 터미널'} 창은 셸로 돌아가요. 창은 직접 닫아 주세요.` : ''}`,
      ok: '세션 닫기',
      danger: true,
    })
    if (!ok) return
    HF.toast('닫는 중…')
    try {
      const r = await HF.api('/api/stop', { sid: x.sid })
      HF.toast(r.text || '세션을 닫았어요')
    } catch (e) { HF.toast(e.message) }
    if (st.panel === x.sid) st.panel = null
    HF.changed('sess-head', null)
    HF.changed('sess-list', null)
    HF.changed('live', null)
    HF.changed('panel', null)
  }

  // [새 창]: 그 세션만 보이는 창을 띄운다 (Mac 앱은 앱 창을 하나 더, 같은 세션이면 있던 창을 앞으로. 브라우저는 새 창)
  function openWindow(sid) {
    if (!sid) return
    window.open(`${location.origin}/?solo=1#session-${sid}`, `hf-${sid}`, 'popup,width=1000,height=720')
  }
  const winIcon = () => HF.s('svg', { width: 16, height: 16, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', 'stroke-width': 1.8, 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': 'true' },
    HF.s('rect', { x: 3, y: 7, width: 14, height: 14, rx: 2 }), HF.s('path', { d: 'M10 3h11v11' }), HF.s('path', { d: 'M21 3l-8 8' }))

  async function openClosedInTerm(sid) {
    try {
      const q = await HF.api('/api/term/start', { resume: sid })
      HF.toast('앱 터미널에서 이어 열었어요')
      HF.changed('sess-head', null)
      if (sst.sid === q.sid) sessions.tick(q.sid)
      else HF.go(`#session-${q.sid}`)
    } catch (e) { HF.toast(e.message) }
  }

  // [새 세션]: 고른 폴더에서 앱 터미널에 Claude Code 를 띄운다
  // 에이전트 목록(/api/agents) → 고르기 칸 목록: 에이전트마다 모델, 모델마다 effort (모델이 받는 것만, 기본값은 그 모델의 기본)
  async function loadAgents() {
    let agents = [{ id: 'claude', name: 'Claude Code', ok: true, models: MODELS.filter(([v]) => v).map(([id, name]) => ({ id, name })), efforts: EFFORTS.filter(([v]) => v).map(([v]) => v) }]
    try { agents = await HF.api('/api/agents') } catch { /* Claude 만 */ }
    return agents
  }
  const EFFORT_NOTE = { low: '가볍게', max: '가장 깊게', ultra: '가장 깊게 + 일을 나눠 맡김', minimal: '가장 가볍게' }
  function agentOpts(agents) {
    const ag = Object.fromEntries(agents.map((a) => [a.id, a]))
    const modelOpts = (id) => [{ value: '', label: '기본값' }, ...(ag[id]?.models || []).map((m) => ({ value: m.id, label: m.desc ? `${m.name} — ${short(m.desc, 48)}` : m.name }))]
    const effortOpts = (id, model) => {
      const m = (ag[id]?.models || []).find((x) => x.id === model)
      const list = m?.efforts || ag[id]?.efforts || []
      return [{ value: '', label: m?.default_effort ? `기본값 (${m.default_effort})` : '기본값' }, ...list.map((e) => ({ value: e, label: EFFORT_NOTE[e] ? `${e} (${EFFORT_NOTE[e]})` : e }))]
    }
    const modelName = (id, model) => (ag[id]?.models || []).find((x) => x.id === model)?.name || model
    return { ag, modelOpts, effortOpts, modelName }
  }

  // ── 세션 프리셋: 에이전트·모델·effort·권한을 미리 정해 두고 새 세션·Job 을 만들 때 골라 쓴다 (고를 때 값을 복사) ──
  const MODE_OPTS = [['', '기본값 (그때그때 물어봄)'], ['auto', 'auto — 위험한 것만 묻고 알아서 진행'], ['acceptEdits', 'acceptEdits — 파일 고치기는 묻지 않음'], ['plan', 'plan — 계획만 세우고 고치지 않음'], ['bypassPermissions', 'bypassPermissions — 아무것도 묻지 않음 (위험)']]
  const AGY_MODE_OPTS = [['', '기본값 — 도우미는 auto, 직접 연 터미널은 매번 물어봄'], ['accept-edits', 'accept-edits — 파일 고치기는 묻지 않고 명령은 물어봄'], ['auto', 'auto — 파일 고치기·안전한 명령은 묻지 않음'], ['plan', 'plan — 계획만 세우고 고치지 않음']]
  const modeOpts = (agent) => (agent === 'agy' ? AGY_MODE_OPTS : MODE_OPTS).map(([value, label]) => ({ value, label }))
  const SANDBOX_OPTS = [['', '기본값'], ['read-only', 'read-only — 읽기만'], ['workspace-write', 'workspace-write — 그 폴더 안에서만 쓰기'], ['danger-full-access', 'danger-full-access — 제한 없음 (위험)']]
  const APPROVAL_OPTS = [['', '기본값'], ['on-request', 'on-request — 필요할 때 물어봄'], ['never', 'never — 묻지 않음']]
  const splitTools = (t) => String(t || '').split(/[,\n]/).map((x) => x.trim()).filter(Boolean)
  async function loadPresets() { try { return await HF.api('/api/presets') } catch { return [] } }
  // 프리셋 한 줄 요약: "Claude Code · Opus · high · auto · 허용 Read, Edit"
  function presetLine(p, o) {
    const perm = p.agent === 'codex'
      ? [p.sandbox && `샌드박스 ${p.sandbox}`, p.approval && `승인 ${p.approval}`]
      : p.agent === 'agy' ? [p.mode && `권한 ${p.mode}`]
      : [p.mode && `권한 ${p.mode}`, p.tools?.length && `허용 ${short(p.tools.join(', '), 40)}`, p.deny?.length && `막음 ${short(p.deny.join(', '), 30)}`]
    return [o.ag[p.agent]?.name || p.agent, p.model ? o.modelName(p.agent, p.model) : '기본 모델', p.effort, ...perm].filter(Boolean).join(' · ')
  }

  const RUN_OPTS = [['', '보이는 세션 — 앱 터미널에 떠서 들여다보고 끼어들 수 있어요'], ['background', '뒤에서 — 화면 없이 부탁마다 새로 돌고 답만 돌려줘요 (Codex·Antigravity 는 읽기만)']]
  const KEEP_OPTS = [['', '대화 이어 가기 — 부탁한 세션이 끝날 때까지 남아 지난 부탁의 맥락을 이어 써요'], ['once', '부탁마다 새로 — 부탁 하나를 마치면 닫고, 다음 부탁은 새 세션에서 받아요']]
  const blankNode = () => ({ name: '', agent: 'claude', model: '', effort: '', mode: '', tools: [], deny: [], sandbox: '', approval: '', desc: '', run: '', workspace: false, once: false, helpers: [] })
  // 도우미 한 줄의 관계 요약
  const waitLabel = (m) => (m < 60 ? `${m}분` : m % 60 ? `${Math.floor(m / 60)}시간 ${m % 60}분` : `${m / 60}시간`)
  const relLine = (n) => `${n.run === 'background' ? '뒤에서 · 부탁마다 새로' : `보이는 세션 · ${n.once ? '부탁마다 새로' : '대화 이어 가기'}${n.workspace ? ' · worktree' : ''}`}${n.wait_min && n.wait_min !== 30 ? ` · 기다림 ${waitLabel(n.wait_min)}` : ''}`
  // 부탁 하나 기다리는 시간 (분): 30 이 기본
  const WAIT_OPTS = [30, 60, 90, 120, 180, 240, 360, 720].map((m) => ({ value: String(m), label: `${waitLabel(m)}${m === 30 ? ' (기본)' : ''}` }))
  // 모든 도구 묻지 않고 쓰기 = 권한 모드 bypassPermissions (Claude Code 에는 "모든 도구" 허용 규칙이 없다: * 는 무시됨. 막을 도구는 이 모드에서도 막힘)
  const ALLOW_ALL_NOTE = '권한 모드를 bypassPermissions 로 해요. 묻지 않고 쓸 도구 목록은 필요 없어지고, 막을 도구는 이 모드에서도 그대로 막아요. .git 같은 보호 폴더도 묻지 않고 고치니 믿는 폴더에서만 쓰세요.'
  // 권한 모드 칸(mi)·도구 칸(ti)·모두 허용 칸(ai)을 서로 맞춘다
  const allowAllSync = (f, mi, ti, ai, agent) => {
    const on = agent === 'claude' && f.value(mi) === 'bypassPermissions'
    f.set(ai, on)
    f.show(ai, agent === 'claude')
    f.show(ti, agent === 'claude' && !on)
  }
  const countNodes = (list) => (list || []).reduce((a, n) => a + 1 + countNodes(n.helpers), 0)

  // 프리셋(저장해 둔 구성) 고치기: 맨 위 세션의 일하는 방식. 그 아래 도우미 트리는 프리셋 화면의 줄마다 [+ 도우미]·[고치기] 로
  async function editPreset(p, agents, intro = '', ok = '저장') {
    const o = agentOpts(agents)
    p = { ...blankNode(), ...p }
    // Claude Code: 권한 모드·도구, Codex: 샌드박스·승인, Antigravity: 권한 모드만 (effort 는 모델 이름에 들어 있음)
    const perms = (f, agent) => { f.show(3, agent !== 'agy'); f.show(4, agent !== 'codex'); f.show(7, agent === 'claude'); for (const j of [8, 9]) f.show(j, agent === 'codex'); allowAllSync(f, 4, 5, 6, agent) }
    let error = ''
    for (;;) {
      const r = await HF.ask({
        title: p.id ? `프리셋 고치기: ${p.name}` : '새 프리셋',
        wide: true, ok,
        body: `${error ? `저장하지 못했어요: ${error}\n\n` : ''}${intro ? `${intro}\n\n` : ''}새 세션이나 Job 을 만들 때 골라 쓰는 저장해 둔 구성이에요. 고를 때 값을 복사해 쓰므로, 여기서 고쳐도 이미 만든 세션·Job 은 그대로예요.${p.helpers.length ? ` 도우미 ${countNodes(p.helpers)}개는 프리셋 화면에서 줄마다 고쳐요.` : ''}`,
        fields: [
          { label: '이름', value: p.name, placeholder: '예: 검토용 (읽기만), 개발 팀' },
          { label: '에이전트', options: agents.map((a) => ({ value: a.id, label: a.ok ? a.name : `${a.name} (설치 안 됨)` })), value: p.agent,
            onchange: (v, f) => { f.options(2, o.modelOpts(v), ''); f.options(3, o.effortOpts(v, ''), ''); f.options(4, modeOpts(v), ''); perms(f, v) } },
          { label: '모델', options: o.modelOpts(p.agent), value: p.model || '', onchange: (v, f) => f.options(3, o.effortOpts(f.value(1), v), f.value(3)) },
          { label: 'effort', options: o.effortOpts(p.agent, p.model), value: p.effort || '' },
          { label: '권한 모드', options: modeOpts(p.agent), value: p.mode || '', onchange: (v, f) => allowAllSync(f, 4, 5, 6, f.value(1)) },
          { label: '묻지 않고 쓸 도구 (쉼표로)', value: (p.tools || []).join(', '), placeholder: '예: Read, Edit, Bash(npm test:*)' },
          { label: '모든 도구 묻지 않고 쓰기', check: true, value: p.mode === 'bypassPermissions', note: ALLOW_ALL_NOTE,
            onchange: (v, f) => { f.set(4, v ? 'bypassPermissions' : (f.value(4) === 'bypassPermissions' ? '' : f.value(4))); allowAllSync(f, 4, 5, 6, f.value(1)) } },
          { label: '막을 도구 (쉼표로)', value: (p.deny || []).join(', '), placeholder: '예: Bash(git push:*)', note: '세션에서는 이 도구들을 묻지 않거나 막고, Job 에 고르면 허용 도구·막을 도구 칸을 채워요.' },
          { label: '샌드박스 (Codex)', options: SANDBOX_OPTS.map(([value, label]) => ({ value, label })), value: p.sandbox || '' },
          { label: '승인 (Codex)', options: APPROVAL_OPTS.map(([value, label]) => ({ value, label })), value: p.approval || '' },
          { label: '맡는 일', value: p.desc || '', placeholder: '예: 코드를 고치고 테스트까지 돌림', note: '이 구성을 다른 곳의 도우미로 가져갈 때 보는 설명이에요.' },
        ],
        onopen: (f) => { perms(f, p.agent) },
      })
      if (!r) return null
      const [name, agent, model, effort, mode, tools, , deny, sandbox, approval, desc] = r
      p = { ...p, name, agent, model, effort, mode, tools: splitTools(tools), deny: splitTools(deny), sandbox, approval, desc }
      try { return (await HF.api('/api/preset/save', { preset: p })).id } catch (e) { error = e.message }
    }
  }

  // 도우미 한 줄 고치기 (저장하지 않고 고친 줄을 돌려준다): 역할 이름·일하는 방식·관계(띄우는 방식·worktree·대화). 프리셋에서 값을 가져와 시작할 수 있다
  // wait: 기다리는 시간 칸을 보일까 (도우미 연결 창은 자기 칸이 있어 끔)
  async function editNode(n, agents, { title = '', intro = '', ok = '확인', presets = [], wait = true } = {}) {
    const o = agentOpts(agents)
    n = { ...blankNode(), ...n }
    const perms = (f, agent) => { f.show(4, agent !== 'agy'); f.show(5, agent !== 'codex'); f.show(8, agent === 'claude'); for (const j of [9, 10]) f.show(j, agent === 'codex'); allowAllSync(f, 5, 6, 7, agent) }
    const rel = (f, run) => { f.show(13, run !== 'background'); f.show(14, run !== 'background') }
    let from = null
    const r = await HF.ask({
      title: title || (n.name ? `도우미 고치기: ${n.name}` : '도우미 더하기'), wide: true, ok,
      body: `${intro ? `${intro}\n\n` : ''}도우미가 꺼져 있을 때 띄우는 방식(에이전트·모델·권한)과, 부탁받을 때의 관계(보이게·뒤에서, 대화 이어 가기·부탁마다 새로)를 정해요. 프리셋이 없어도 되고, 있으면 값을 가져와 시작할 수 있어요.`,
      fields: [
        { label: '역할 이름 (부탁하는 쪽에 보여요)', value: n.name, placeholder: '예: 코드 리뷰, 그림 그리기' },
        { label: '프리셋에서 가져오기', options: [{ value: '', label: presets.length ? '가져오지 않음' : '저장해 둔 구성이 없어요' }, ...presets.map((x) => ({ value: x.id, label: `${x.name} · ${o.ag[x.agent]?.name || x.agent}${x.helpers?.length ? ` · 도우미 ${countNodes(x.helpers)}` : ''}` }))], value: '',
          onchange: (v, f) => {
            from = presets.find((x) => x.id === v) || null
            if (!from) return
            if (!f.value(0).trim()) f.set(0, from.name)
            f.set(2, from.agent)
            f.options(3, o.modelOpts(from.agent), from.model || ''); f.options(4, o.effortOpts(from.agent, from.model), from.effort || ''); f.options(5, modeOpts(from.agent), from.mode || '')
            f.set(6, (from.tools || []).join(', ')); f.set(8, (from.deny || []).join(', ')); f.set(9, from.sandbox || ''); f.set(10, from.approval || ''); f.set(11, from.desc || '')
            perms(f, from.agent)
          }, note: '고르면 그 구성의 값과 (이 줄에 도우미가 없으면) 그 아래 도우미까지 가져와요. 가져온 뒤에는 따로예요.' },
        { label: '에이전트', options: agents.map((a) => ({ value: a.id, label: a.ok ? a.name : `${a.name} (설치 안 됨)` })), value: n.agent,
          onchange: (v, f) => { f.options(3, o.modelOpts(v), ''); f.options(4, o.effortOpts(v, ''), ''); f.options(5, modeOpts(v), ''); perms(f, v) } },
        { label: '모델', options: o.modelOpts(n.agent), value: n.model || '', onchange: (v, f) => f.options(4, o.effortOpts(f.value(2), v), f.value(4)) },
        { label: 'effort', options: o.effortOpts(n.agent, n.model), value: n.effort || '' },
        { label: '권한 모드', options: modeOpts(n.agent), value: n.mode || '', onchange: (v, f) => allowAllSync(f, 5, 6, 7, f.value(2)) },
        { label: '묻지 않고 쓸 도구 (쉼표로)', value: (n.tools || []).join(', '), placeholder: '예: Read, Edit' },
        { label: '모든 도구 묻지 않고 쓰기', check: true, value: n.mode === 'bypassPermissions', note: ALLOW_ALL_NOTE,
          onchange: (v, f) => { f.set(5, v ? 'bypassPermissions' : (f.value(5) === 'bypassPermissions' ? '' : f.value(5))); allowAllSync(f, 5, 6, 7, f.value(2)) } },
        { label: '막을 도구 (쉼표로)', value: (n.deny || []).join(', '), placeholder: '예: Bash(git push:*)' },
        { label: '샌드박스 (Codex)', options: SANDBOX_OPTS.map(([value, label]) => ({ value, label })), value: n.sandbox || '' },
        { label: '승인 (Codex)', options: APPROVAL_OPTS.map(([value, label]) => ({ value, label })), value: n.approval || '' },
        { label: '맡는 일', value: n.desc || '', placeholder: '예: 바뀐 코드를 읽고 문제를 찾아 알려 줌', note: '부탁하는 쪽이 무엇을 맡기면 좋을지 보는 한 줄이에요.' },
        { label: '띄우는 방식', options: RUN_OPTS.map(([value, label]) => ({ value, label })), value: n.run || '', onchange: (v, f) => rel(f, v) },
        { label: 'worktree로 작업', check: true, value: !!n.workspace, note: '보이는 세션일 때만. 원래 폴더는 그대로 두고, 바뀐 것은 그 세션의 [바뀐 내용]에서 넣거나 버려요.' },
        { label: '대화', options: KEEP_OPTS.map(([value, label]) => ({ value, label })), value: n.once ? 'once' : '', note: '부탁할 때 Claude 가 "새로 시작"을 골라 이번만 새 대화로 받게 할 수도 있어요.' },
        { label: '부탁 하나 기다리는 시간', options: WAIT_OPTS, value: String(n.wait_min || 30),
          note: '도우미에게 보낸 뒤 이만큼 지나도 끝나지 않으면 기다리기를 그만둬요(도우미는 하던 일을 계속해요). 차례를 기다리는 시간은 따로 재요. 그림 여러 장처럼 오래 걸리는 일이면 늘려요.' },
      ],
      onopen: (f) => { perms(f, n.agent); rel(f, n.run); f.show(15, wait) },
    })
    if (!r) return null
    const [name, , agent, model, effort, mode, tools, , deny, sandbox, approval, desc, run, workspace, keep, waitStr] = r
    const bg = run === 'background'
    const helpers = n.helpers?.length ? n.helpers : JSON.parse(JSON.stringify(from?.helpers || []))
    const waitMin = Number(waitStr) || 30
    return { ...n, id: undefined, name: String(name || '').trim(), agent, model, effort, mode, tools: splitTools(tools), deny: splitTools(deny), sandbox, approval, desc, run, workspace: bg ? false : !!workspace, once: bg ? false : keep === 'once', helpers, wait_min: wait ? (waitMin === 30 ? null : waitMin) : (n.wait_min ?? null) }
  }

  // ── 도우미 트리 다루기: path = [i, j, …] (맨 위 프리셋의 helpers 안 자리) ──
  const nodeAt = (root, path) => path.reduce((n, i) => n?.helpers?.[i], root)
  const cloneTree = (x) => JSON.parse(JSON.stringify(x))
  async function savePreset(p) { try { await HF.api('/api/preset/save', { preset: p }); return true } catch (e) { HF.toast(`저장하지 못했어요: ${e.message}`); return false } }
  async function addHelperAt(root, path, agents, list) {
    const parent = nodeAt(root, path)
    const n = await editNode({}, agents, { title: `"${parent.name}" 에 도우미 더하기`, ok: '더하기', presets: list.filter((x) => x.id !== root.id) })
    if (!n) return false
    const r2 = cloneTree(root)
    const pp = nodeAt(r2, path)
    pp.helpers = [...(pp.helpers || []), n]
    return savePreset(r2)
  }
  async function editHelperAt(root, path, agents, list) {
    const n = await editNode(nodeAt(root, path), agents, { ok: '저장', presets: list.filter((x) => x.id !== root.id) })
    if (!n) return false
    const r2 = cloneTree(root)
    nodeAt(r2, path.slice(0, -1)).helpers[path[path.length - 1]] = n
    return savePreset(r2)
  }
  async function removeHelperAt(root, path) {
    const n = nodeAt(root, path)
    const below = countNodes(n.helpers)
    if (!(await HF.ask({ title: '도우미를 뺄까요?', body: `"${root.name}" 구성에서 "${n.name}" 도우미${below ? `와 그 아래 도우미 ${below}개` : ''}를 빼요. 이 구성으로 이미 띄운 세션은 그대로예요.`, ok: '빼기', danger: true }))) return false
    const r2 = cloneTree(root)
    nodeAt(r2, path.slice(0, -1)).helpers.splice(path[path.length - 1], 1)
    return savePreset(r2)
  }

  // ── 프리셋 나무: 저장해 둔 구성마다 그 도우미 트리를 들여 쓴다 (4단계까지). 맨 위 줄 [+ 도우미]·[새 세션]·[고치기]·[지우기], 도우미 줄 [+ 도우미]·[고치기]·[빼기] ──
  function drawPresetTree(box, agents, list, redraw) {
    const { h } = HF
    const o = agentOpts(agents)
    const rows = []
    const walk = (root, n, path, depth) => {
      rows.push({ root, n, path, depth })
      if (depth >= 3) return
      ;(n.helpers || []).forEach((c, i) => walk(root, c, [...path, i], depth + 1))
    }
    for (const p of list) walk(p, p, [], 0)
    const btn = (label, title, fn, cls = 'btn quiet sm') => h('button', { class: cls, type: 'button', title, onclick: async () => { if (await fn()) redraw() } }, label)
    const row = ({ root, n, path, depth }) => h('div', { class: `ptree-row ag-${n.agent}${depth ? ' sub' : ''}`, style: `--d:${depth}`, 'data-preset': depth ? null : root.id },
      h('span', { class: 'ptree-dot', 'aria-hidden': 'true' }),
      h('div', { class: 'grow' },
        h('b', {}, n.name),
        depth ? h('span', { class: 'tlabel' }, `도우미 · ${depth + 1}단계`) : null,
        depth ? h('span', { class: `tlabel${n.run !== 'background' && n.once ? ' once' : ''}`, title: n.run === 'background' ? '화면 없이 부탁마다 새로 돌아요' : n.once ? '부탁 하나를 마치면 닫혀요' : '부탁한 세션이 끝날 때까지 남아 맥락을 이어 써요' }, relLine(n)) : null,
        h('div', { class: 'sub' }, presetLine(n, o)),
        n.desc ? h('div', { class: 'sub' }, `맡는 일: ${n.desc}`) : null),
      depth < 3 ? btn('+ 도우미', '이 줄 아래에 도우미를 더해요', () => addHelperAt(root, path, agents, list)) : null,
      depth ? null : h('button', { class: 'btn quiet sm', type: 'button', title: '이 구성으로 새 세션', onclick: () => startWithPreset(root.id) }, '새 세션'),
      depth ? btn('고치기', '이 도우미의 일하는 방식·관계를 고쳐요', () => editHelperAt(root, path, agents, list)) : btn('고치기', '', () => editPreset(root, agents, '', '저장')),
      depth
        ? btn('빼기', `"${root.name}" 구성에서 이 도우미를 빼요`, () => removeHelperAt(root, path), 'btn quiet sm danger-text')
        : h('button', { class: 'btn quiet sm danger-text', type: 'button', 'aria-label': `${n.name} 지우기`, onclick: async () => {
          if (!(await HF.ask({ title: '프리셋을 지울까요?', body: `"${n.name}" 프리셋을 지워요. 이 프리셋으로 만든 세션·Job 은 그대로이고, 다른 구성에 가져간 사본도 그대로예요.`, ok: '지우기', danger: true }))) return
          try { await HF.api('/api/preset/delete', { id: root.id }); redraw() } catch (e) { HF.toast(e.message) }
        } }, '지우기'))
    box.replaceChildren(...(rows.length ? rows.map(row) : [h('p', { class: 'sempty' }, '아직 프리셋이 없어요. [+ 새 프리셋] 으로 만들거나, 세션에서 도우미를 붙인 뒤 [구성 저장] 으로 남겨요.')]))
  }
  // 이 프리셋으로 새 세션: 네이티브 앱 칸 안이면 앱의 새 세션 창으로, 아니면 이 화면의 새 세션 창으로
  function startWithPreset(id) {
    store.set('spreset', id)
    const native = window.webkit?.messageHandlers?.hf
    if (native && document.documentElement.classList.contains('embed')) native.postMessage({ newSession: id })
    else newSession()
  }

  // ── 프리셋 화면 (#presets): 나무와 [+ 새 프리셋]. 주소 #presets-new · #presets-sub-<id> · #presets-edit-<id> · #presets-run-<id> 로 그 동작을 바로 연다 ──
  const presets = {
    busy: false,
    shownAt: 0,
    // 주기 새로 읽기: 처음 한 번(주소의 동작까지), 그 뒤로 15초마다 (창이 떠 있으면 건드리지 않는다)
    async tick(act, id) {
      if (!this.shownAt) return this.show(act, id)
      if (Date.now() - this.shownAt > 15000 && !document.querySelector('dialog[open]')) return this.show()
    },
    async show(act, id) {
      this.shownAt = Date.now()
      const { h } = HF
      const box = $('presets-tree')
      if (!box) return
      const agents = await loadAgents()
      const redraw = async () => { const list = await loadPresets(); drawPresetTree(box, agents, list, redraw); return list }
      if (!$('presets-new').dataset.on) {
        $('presets-new').dataset.on = '1'
        $('presets-new').addEventListener('click', async () => { if (await editPreset({}, agents, '', '저장')) redraw() })
      }
      const list = await redraw()
      if (!act || this.busy) return
      this.busy = true
      history.replaceState(null, '', '#presets')
      try {
        const p = list.find((x) => x.id === id)
        if (act === 'new') { if (await editPreset({}, agents, '', '저장')) await redraw() }
        else if (act === 'sub' && p) { if (await addHelperAt(p, [], agents, list)) await redraw() }
        else if (act === 'edit' && p) { if (await editPreset(p, agents, '', '저장')) await redraw() }
        else if (act === 'run' && p) startWithPreset(p.id)
        void h
      } finally { this.busy = false }
    },
  }

  async function managePresets() {
    const { h } = HF
    const agents = await loadAgents()
    let dlg = $('preset-dlg')
    if (!dlg) {
      dlg = h('dialog', { id: 'preset-dlg', class: 'ask wide', 'aria-labelledby': 'preset-title' })
      document.body.append(dlg)
      dlg.addEventListener('cancel', (e) => { if (document.getElementById('ask')?.open) e.preventDefault() })
    }
    const draw = async () => {
      const list = await loadPresets()
      const o = agentOpts(agents)
      const row = (p) => h('div', { class: `pset-row ag-${p.agent}` },
        h('div', { class: 'grow' }, h('b', {}, p.name),
          h('div', { class: 'sub' }, presetLine(p, o)),
          p.desc ? h('div', { class: 'sub' }, `맡는 일: ${p.desc}`) : null,
          p.helpers?.length ? h('div', { class: 'psubs' }, h('span', { class: 'sub' }, '도우미'), p.helpers.map((x) => h('span', { class: 'pill' }, x.name))) : null),
        h('button', { class: 'btn quiet sm', type: 'button', onclick: async () => { if (await editPreset(p, agents, '', '저장')) draw() } }, '고치기'),
        h('button', { class: 'btn quiet sm danger-text', type: 'button', 'aria-label': `${p.name} 지우기`, onclick: async () => {
          if (!(await HF.ask({ title: '프리셋을 지울까요?', body: `"${p.name}" 프리셋을 지워요. 이 프리셋으로 만든 세션·Job 은 그대로예요.`, ok: '지우기', danger: true }))) return
          try { await HF.api('/api/preset/delete', { id: p.id }); draw() } catch (e) { HF.toast(e.message) }
        } }, '지우기'))
      const tree = h('div', { class: 'ptree pset-list' })
      drawPresetTree(tree, agents, list, draw)
      void row
      dlg.replaceChildren(h('div', { class: 'ask-form' },
        h('h2', { id: 'preset-title' }, '세션 프리셋'),
        h('p', { class: 'sub' }, '에이전트·모델·effort·권한과 도우미 구성을 묶어 두면, 새 세션이나 Job 을 만들 때 골라서 한 번에 채워요. 도우미는 그 아래에 들여 써요 (4단계까지).'),
        tree,
        h('div', { class: 'ask-acts' },
          h('button', { class: 'btn ghost', type: 'button', onclick: async () => { if (await editPreset({}, agents, '', '저장')) draw() } }, '+ 새 프리셋'),
          h('button', { class: 'btn', type: 'button', onclick: () => dlg.close() }, '닫기'))))
    }
    await draw()
    if (!dlg.open) dlg.showModal()
  }

  // [새 세션]: 프리셋을 드롭다운에서 골라 폴더에서 앱 터미널에 띄운다. 쓸 수 있는 프리셋이 없으면 먼저 만들게 하고(만들면 그것으로),
  // 옆의 [고치기]·[+ 새 프리셋] 으로 그 자리에서 고치거나 더 만든다. 마지막에 시작한 것을 기억한다
  async function newSession() {
    const { h } = HF
    let folders = []
    try { folders = await HF.api('/api/folders') } catch { /* 직접 적기 */ }
    const agents = await loadAgents()
    const o = agentOpts(agents)
    const ok = (p) => !!o.ag[p.agent]?.ok
    let presets = await loadPresets()
    let pick = store.get('spreset', '')
    if (!presets.some(ok)) {
      // 프리셋이 없으면 먼저 만들게 한다. 안 만들면(취소) 프리셋이 필요 없는 "터미널만" 으로 창을 연다
      const id = await editPreset({}, agents, '쓸 수 있는 프리셋이 아직 없어요. 에이전트·모델·effort·권한을 프리셋으로 먼저 만들면, 그 프리셋으로 새 세션을 시작해요. (터미널만 열려면 취소)', '만들고 계속')
      if (id) {
        presets = await loadPresets()
        pick = id
      } else pick = '__shell__'
    }
    const home = st.graph?.home || folders.map((f) => f.match(/^\/Users\/[^/]+/)?.[0]).find(Boolean)
    let dlg = $('newsess-dlg')
    if (!dlg) {
      dlg = h('dialog', { id: 'newsess-dlg', class: 'ask wide', 'aria-labelledby': 'nsp-title' })
      document.body.append(dlg)
      // 프리셋 편집 창이 위에 떠 있을 때 Esc 는 그 창만 닫는다
      dlg.addEventListener('cancel', (e) => { if ($('ask')?.open) e.preventDefault() })
    }
    // "터미널만": 프리셋 대신 고르면 Claude Code·Codex 없이 로그인 셸만 연다
    const SHELL = '__shell__'
    const sel = h('select', { id: 'nsp-preset', 'aria-describedby': 'nsp-sum', onchange: () => { pick = sel.value; drawSum() } })
    const sum = h('small', { class: 'ask-note', id: 'nsp-sum' })
    const editBtn = h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => {
      const p = presets.find((x) => x.id === pick)
      if (p && (await editPreset(p, agents, '', '저장'))) await reload()
    } }, '고치기')
    const newBtn = h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { const id = await editPreset({}, agents, '', '저장'); if (id) await reload(id) } }, '+ 새 프리셋')
    // 도우미 구성: 고른 프리셋의 도우미 트리를 사본으로 가져와 이 세션만 고친다 (프리셋은 그대로). [구성으로 저장] 으로 새 프리셋에 남길 수 있다
    let tree = []
    let treeFor = null
    const treeBox = h('div', { class: 'nsp-tree', id: 'nsp-tree' })
    const drawTree = () => {
      const rows = []
      const walk = (list, path, depth) => list.forEach((n, i) => {
        const pth = [...path, i]
        rows.push(h('div', { class: `ptree-row ag-${n.agent} sub`, style: `--d:${depth}` },
          h('span', { class: 'ptree-dot', 'aria-hidden': 'true' }),
          h('div', { class: 'grow' }, h('b', {}, n.name), h('span', { class: 'tlabel' }, relLine(n)), h('div', { class: 'sub' }, presetLine(n, o))),
          depth < 2 ? h('button', { class: 'btn quiet sm', type: 'button', onclick: async () => { const c = await editNode({}, agents, { title: `"${n.name}" 아래에 도우미 더하기`, ok: '더하기', presets }); if (c) { nodeAt({ helpers: tree }, pth).helpers = [...(n.helpers || []), c]; drawTree() } } }, '+ 아래') : null,
          h('button', { class: 'btn quiet sm', type: 'button', onclick: async () => { const c = await editNode(n, agents, { ok: '저장', presets }); if (c) { nodeAt({ helpers: tree }, path).helpers ? (nodeAt({ helpers: tree }, path).helpers[i] = c) : (tree[i] = c); drawTree() } } }, '고치기'),
          h('button', { class: 'btn quiet sm danger-text', type: 'button', onclick: () => { const parent = path.length ? nodeAt({ helpers: tree }, path) : { helpers: tree }; parent.helpers.splice(i, 1); if (!path.length) tree = parent.helpers; drawTree() } }, '빼기')))
        if (depth < 2) walk(n.helpers || [], pth, depth + 1)
      })
      walk(tree, [], 0)
      treeBox.replaceChildren(...rows, h('div', { class: 'ask-row' },
        h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => { const c = await editNode({}, agents, { title: '도우미 더하기', ok: '더하기', presets }); if (c) { tree.push(c); drawTree() } } }, '+ 도우미'),
        h('small', { class: 'ask-note' }, tree.length ? `도우미 ${countNodes(tree)}개 — 이 세션이 필요할 때 띄워 일을 맡겨요 (도우미 도구 helper_ask)` : '도우미 없이 시작해요. 시작한 뒤에도 세션 위쪽 [+ 도우미 연결] 로 붙일 수 있어요.')))
    }
    const saveTreeBtn = h('button', { class: 'btn ghost sm', type: 'button', title: '고른 프리셋의 설정과 지금 도우미 구성을 새 프리셋으로 남겨요', onclick: async () => {
      const p = presets.find((x) => x.id === pick)
      if (!p) return
      const r = await HF.ask({ title: '구성으로 저장', ok: '저장', body: '고른 프리셋의 일하는 방식과 지금 도우미 구성을 새 프리셋으로 남겨요.', fields: [{ label: '이름', value: `${p.name} 팀`, placeholder: '예: 개발 팀' }] })
      if (!r) return
      try { const q = await HF.api('/api/preset/save', { preset: { ...cloneTree(p), id: '', name: r[0], helpers: cloneTree(tree) } }); await reload(q.id); HF.toast('구성을 프리셋으로 남겼어요') } catch (e) { HF.toast(e.message) }
    } }, '구성으로 저장')
    const folderIn = h('input', { id: 'nsp-folder', value: folders[0] ? tilde(folders[0], home) : '', placeholder: '~/dev/my-project', list: 'nsp-folders', autocomplete: 'off' })
    // 새 작업 공간: 그 저장소의 복사본(git worktree)에서 일하고, 끝나면 원래 폴더에 넣기·브랜치로 남기기·버리기
    const wsIn = h('input', { type: 'checkbox', id: 'nsp-ws', checked: store.get('nspws', '') === '1' || null, onchange: () => store.set('nspws', wsIn.checked ? '1' : '') })
    // 폴더를 적거나 고르면 git 정보를 저절로 읽는다: 저장소인지·브랜치·바뀐 파일 수. 저장소가 아니면 작업 공간 고르기를 끈다
    const gitLine = h('small', { class: 'ask-note nsp-git', id: 'nsp-git' })
    let gitSeq = 0, gitTimer = null
    const readGit = () => {
      clearTimeout(gitTimer)
      gitTimer = setTimeout(async () => {
        const my = ++gitSeq
        const path = folderIn.value.trim()
        if (!path) { gitLine.textContent = ''; wsIn.disabled = false; return }
        let g = null
        try { g = await HF.api(`/api/git-info?path=${encodeURIComponent(path)}`, null, { timeout: 8000 }) } catch { return }
        if (my !== gitSeq) return
        const can = !!(g.git && g.commits)
        wsIn.disabled = !can
        if (!can) wsIn.checked = false
        gitLine.classList.toggle('warn', !g.exists)
        gitLine.textContent = !g.exists ? '폴더가 없어요'
          : !g.git ? 'git 저장소가 아니에요 (worktree로 작업은 git 저장소에서만)'
          : !g.commits ? 'git 저장소 · 아직 커밋이 없어요 (worktree로 작업은 커밋이 있어야 해요)'
          : `git 저장소 · ${g.branch ? `브랜치 ${g.branch}` : `커밋 ${g.head} (브랜치 없음)`} · ${g.dirty ? `커밋 안 한 변경 ${g.dirty >= 200 ? '200개 넘게' : `${g.dirty}개`}` : '바뀐 것 없음'}`
      }, 350)
    }
    folderIn.addEventListener('input', readGit)
    folderIn.addEventListener('change', readGit)
    const textIn = h('textarea', { id: 'nsp-text', rows: 3, placeholder: '예: 이 폴더의 README 를 읽고 무엇을 하는 프로젝트인지 알려 줘' })
    const err = h('p', { class: 'nsp-err', role: 'alert', hidden: true })
    const startBtn = h('button', { class: 'btn', type: 'submit', title: '⌘+Enter' }, '시작')
    const textField = h('label', { class: 'ask-field', for: 'nsp-text' }, h('span', {}, '첫 마디 (선택)'), textIn)
    const treeField = h('div', { class: 'ask-field' }, h('span', {}, h('span', {}, '도우미 '), saveTreeBtn), treeBox)
    const drawSum = () => {
      const shell = pick === SHELL
      const p = presets.find((x) => x.id === pick)
      sum.textContent = shell ? '로그인 셸(zsh)만 열어요. 그 안에서 claude 나 codex 를 치면 그때부터 세션이에요.' : p ? presetLine(p, o) : ''
      if (treeFor !== pick) { treeFor = pick; tree = cloneTree(p?.helpers || []); drawTree() }
      treeField.hidden = shell || !p
      saveTreeBtn.disabled = !p
      editBtn.disabled = !p
      startBtn.disabled = !shell && (!p || !ok(p))
      textField.hidden = shell
    }
    const drawSel = () => {
      if (pick !== SHELL && !presets.some((p) => p.id === pick && ok(p))) pick = presets.find(ok)?.id || ''
      const opt = (p) => h('option', { value: p.id, selected: p.id === pick || null, disabled: !ok(p) || null }, ok(p) ? p.name : `${p.name} (${o.ag[p.agent]?.name || p.agent} 설치 안 됨)`)
      const groups = agents.filter((a) => presets.some((p) => p.agent === a.id))
      sel.replaceChildren(...(groups.length > 1 ? groups.map((a) => h('optgroup', { label: a.name }, presets.filter((p) => p.agent === a.id).map(opt))) : presets.map(opt)),
        h('optgroup', { label: '터미널' }, h('option', { value: SHELL, selected: pick === SHELL || null }, '터미널만 (Claude Code 없이)')))
      drawSum()
    }
    const reload = async (select) => { presets = await loadPresets(); if (select) pick = select; drawSel() }
    const pickFolder = h('button', { class: 'btn ghost sm', type: 'button', onclick: async () => {
      try { const q = await HF.api('/api/pick-folder', { start: folderIn.value || undefined }); if (q.path) { folderIn.value = tilde(q.path.replace(/\/$/, ''), home); readGit() } } catch (e) { HF.toast(e.message) }
      folderIn.focus()
    } }, 'Finder에서 고르기')
    const form = h('form', { class: 'ask-form', onsubmit: async (e) => {
      e.preventDefault()
      const p = presets.find((x) => x.id === pick)
      const folder = folderIn.value.trim()
      const fail = (m) => { err.textContent = m; err.hidden = false }
      if (pick === SHELL) {
        if (!folder) { folderIn.focus(); return fail('폴더를 골라 주세요') }
        startBtn.disabled = true
        try {
          const q = await HF.api('/api/term/start', { agent: 'shell', folder, workspace: wsIn.checked || undefined })
          store.set('spreset', SHELL)
          dlg.close()
          HF.go(`#session-${q.sid}`)
        } catch (e2) { fail(e2.message); startBtn.disabled = false }
        return
      }
      if (!p) return fail('프리셋을 골라 주세요')
      if (!folder) { folderIn.focus(); return fail('폴더를 골라 주세요') }
      const perm = p.agent === 'codex' ? { sandbox: p.sandbox || undefined, approval: p.approval || undefined } : p.agent === 'agy' ? { mode: p.mode || undefined } : { mode: p.mode || undefined, tools: p.tools || [], deny: p.deny || [] }
      startBtn.disabled = true
      try {
        // 도우미는 창에서 짠 트리를 보낸다 (프리셋의 트리를 그대로 두었으면 그 사본, 다 뺐으면 빈 트리)
        const q = await HF.api('/api/term/start', { agent: p.agent, folder, model: p.model || undefined, effort: p.effort || undefined, text: textIn.value.trim() || undefined, workspace: wsIn.checked || undefined, helpers: tree, ...perm })
        store.set('spreset', p.id)
        dlg.close()
        HF.go(`#session-${q.sid}`)
      } catch (e2) { fail(e2.message); startBtn.disabled = false }
    } },
      h('h2', { id: 'nsp-title' }, '새 세션'),
      h('p', { class: 'ask-body' }, '프리셋을 고르고 폴더를 정하면 앱 안 터미널에 화면 그대로 띄워요. 앱을 끄면 세션도 끝나고, 다시 켜면 같은 설정으로 이어서 열어요.'),
      h('label', { class: 'ask-field', for: 'nsp-preset' }, h('span', {}, '프리셋'), h('div', { class: 'ask-row nsp-prow' }, sel, editBtn, newBtn), sum),
      h('label', { class: 'ask-field', for: 'nsp-folder' }, h('span', {}, '폴더'), h('div', { class: 'ask-row' }, folderIn, pickFolder),
        h('datalist', { id: 'nsp-folders' }, folders.map((f) => h('option', { value: tilde(f, home) }))), gitLine),
      h('label', { class: 'nsp-ws', for: 'nsp-ws' }, wsIn, h('span', {}, h('b', {}, 'worktree로 작업'), ' — 원래 폴더는 그대로 두고 git worktree 에서 일해요. 끝나면 [바뀐 내용] 에서 원래 폴더에 넣거나 브랜치로 남기거나 버려요. git 저장소만')),
      treeField,
      textField,
      err,
      h('div', { class: 'ask-acts' }, h('button', { class: 'btn quiet', type: 'button', onclick: () => dlg.close() }, '취소'), startBtn))
    dlg.replaceChildren(form)
    drawSel()
    readGit()
    dlg.showModal()
    sel.focus()
  }

  // ── 대화 칸 (말풍선 + 입력창) ──
  // 대화 칸 하나를 맡는 것(c): sid, data, el, sig, askSig, stick, ac, cmds, cmdsFor, key(입력창 id 뒤에 붙임), rerender.
  // 한 칸 보기는 sst 자신이 이 역할을 하고, 여러 칸 보기는 대화 모드인 칸마다 하나씩 만든다 (paneChat)
  // / 자동완성: 입력창 첫 낱말이 / 로 시작하면 쓸 수 있는 명령을 보여 준다
  async function loadCmds(c, sid) {
    if (c.cmdsFor === sid && c.cmds?.commands?.length) return
    try { c.cmds = await HF.api(`/api/host/commands?sid=${encodeURIComponent(sid)}`); c.cmdsFor = sid } catch { /* 다음에 */ }
  }
  function acCan(c) { const d = c.data; return !!d && d.kind !== 'auto' && d.agent !== 'codex' && d.agent !== 'agy' && (d.kind === 'app' || !d.live) }
  function updateAc(c) {
    const el = c.el
    if (!el) return
    const v = el.ta.value
    const m = /^\/(\S*)$/.exec(v)
    const list = c.cmds?.commands || []
    if (!m || !acCan(c) || !list.length) { el.ac.hidden = true; c.ac.items = []; return }
    const q = m[1].toLowerCase()
    const term = new Set(c.cmds.terminal_only || [])
    const score = (c) => { const names = [c.name, ...(c.aliases || [])].map((x) => x.toLowerCase()); return names.some((x) => x.startsWith(q)) ? 0 : names.some((x) => x.includes(q)) ? 1 : 9 }
    const items = list.map((c) => ({ c, sc: score(c) })).filter((x) => x.sc < 9).sort((a, b) => a.sc - b.sc || a.c.name.localeCompare(b.c.name)).slice(0, 40).map((x) => x.c)
    c.ac.items = items
    c.ac.i = Math.min(c.ac.i, Math.max(0, items.length - 1))
    if (!items.length) { el.ac.hidden = true; return }
    const { h } = HF
    HF.fill(el.ac, items.map((m, i) => h('button', { type: 'button', class: `acitem${i === c.ac.i ? ' on' : ''}${term.has(m.name) ? ' off' : ''}`, role: 'option', 'aria-selected': i === c.ac.i ? 'true' : 'false',
      onmousedown: (e) => { e.preventDefault(); pickAc(c, i) } },
      h('span', { class: 'acname' }, `/${m.name}`, m.argumentHint ? h('small', {}, ` ${short(String(m.argumentHint), 28)}`) : null),
      h('span', { class: 'acdesc' }, term.has(m.name) ? '터미널에서만 돼요' : short(String(m.description || '').replace(/\s+/g, ' '), 90)))))
    el.ac.hidden = false
    el.ac.querySelector('.acitem.on')?.scrollIntoView({ block: 'nearest' })
  }
  function pickAc(c, i) {
    const m = c.ac.items[i]
    if (!m || !c.el) return
    c.el.ta.value = `/${m.name} `
    setDraft(c.sid, c.el.ta.value)
    c.el.ac.hidden = true
    c.el.ta.focus()
  }

  // 대화 칸의 뼈대 (머리, 말 목록, 입력창). 입력창은 다시 그리지 않아 쓰던 글이 남는다
  function chatShell(c = sst) {
    if (c.el) return c.el
    const { h } = HF
    const k = c.key ? `-${c.key}` : ''
    const ta = h('textarea', { id: `sess-input${k}`, class: 'sess-input', rows: 2, 'aria-label': '이 세션에 할 말', placeholder: '이 세션에 할 말 (Enter 보내기, Shift+Enter 줄바꿈)',
      'aria-autocomplete': 'list', 'aria-controls': `sess-ac${k}`,
      oninput: () => { setDraft(c.sid, ta.value); c.ac.i = 0; updateAc(c) },
      onblur: () => { setTimeout(() => { if (c.el) c.el.ac.hidden = true }, 150) },
      onkeydown: (e) => {
        const open = !c.el.ac.hidden && c.ac.items.length
        if (open && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) { e.preventDefault(); c.ac.i = (c.ac.i + (e.key === 'ArrowDown' ? 1 : -1) + c.ac.items.length) % c.ac.items.length; updateAc(c); return }
        if (open && (e.key === 'Tab' || (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229))) { e.preventDefault(); pickAc(c, c.ac.i); return }
        if (open && e.key === 'Escape') { e.preventDefault(); c.el.ac.hidden = true; return }
        if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229) { e.preventDefault(); sendSay(c) }
      } })
    const ac = h('div', { id: `sess-ac${k}`, class: 'sac', role: 'listbox', 'aria-label': '/ 명령', hidden: true })
    const btn = h('button', { class: 'btn', type: 'submit' }, '보내기')
    const hint = h('p', { class: 'sub shint' })
    // 끝난 세션을 다시 띄울 때 쓸 모델·effort
    const pick = (id, label, list) => { const sel = h('select', { id }, list.map(([v, l]) => h('option', { value: v }, l))); return [sel, h('label', { class: 'sopt', for: id }, h('span', {}, label), sel)] }
    const [model, mBox] = pick(`sess-model${k}`, '모델', MODELS)
    const [effort, eBox] = pick(`sess-effort${k}`, 'effort', EFFORTS)
    const opts = h('div', { class: 'sopts' }, mBox, eBox)
    const form = h('form', { class: 'scomp', onsubmit: (e) => { e.preventDefault(); sendSay(c) } }, ac, h('div', { class: 'srow' }, ta, btn), opts, hint)
    const head = h('div', { class: 'chead' })
    const msgs = h('div', { class: 'smsgs', onscroll: () => { c.stick = msgs.scrollHeight - msgs.scrollTop - msgs.clientHeight < 60 } })
    // 앱 세션이 묻는 것 (허락, 보기 질문): 대화 아래, 입력창 위에 늘 보이게
    const asks = h('div', { class: 'sasks', role: 'region', 'aria-label': '세션이 묻는 것', hidden: true })
    // 도우미: 연결한 도우미 세션과 부탁 카드 (터미널 보기·대화 보기 모두 위쪽에)
    const help = h('div', { class: 'shelp', role: 'region', 'aria-label': '도우미', hidden: true })
    c.el = { head, msgs, asks, form, ta, btn, hint, opts, model, effort, ac, help }
    return c.el
  }

  function renderChatEmpty() {
    sst.el = null
    const { h } = HF
    HF.fill($('sess-chat'), window.HFWB
      ? h('div', { class: 'wb-sempty' }, h('p', {}, '왼쪽 탐색에서 세션을 누르면 여기에 탭으로 열려요.'), h('p', { class: 'sub' }, h('kbd', {}, '⌘P'), ' 로 이름을 쳐서 열거나 ', h('kbd', {}, '⌘N'), ' 으로 새 세션을 시작해요.'), h('button', { class: 'btn', type: 'button', onclick: () => newSession() }, '+ 새 세션'))
      : h('p', { class: 'sempty' }, '왼쪽에서 세션을 고르면 대화가 보이고, 아래 입력창으로 이어서 말할 수 있어요.'))
  }

  function msgRows(events, pending, app, who = 'Claude') {
    const { h } = HF
    const out = []
    let tools = null
    const toolBox = (items) => {
      const names = [...new Set(items.filter((e) => e.kind === 'tool').map((e) => e.text.split(' ')[0]))]
      const bad = items.some((e) => e.ok === false)
      return h('details', { class: `tools${bad ? ' bad' : ''}`, 'data-k': `t:${items[0].at || ''}:${String(items[0].text).slice(0, 40)}` },
        h('summary', {}, `도구 ${items.filter((e) => e.kind === 'tool').length}번${names.length ? `: ${short(names.join(', '), 60)}` : ''}${bad ? ' (오류 있음)' : ''}`),
        h('ol', {}, items.map((e) => h('li', { class: `${e.kind === 'tool_result' ? 'r' : ''}${e.ok === false ? ' bad' : ''}` }, e.kind === 'tool_result' ? `↳ ${short(e.text.replace(/\s+/g, ' '), 200)}` : e.text))))
    }
    let k = ''
    const bubble = (cls, who, body, at) => h('div', { class: `msg ${cls}`, 'data-k': k }, h('span', { class: 'who' }, who, at ? ` · ${hm(at)}` : ''), h('div', { class: 'bub' }, body))
    for (const e of events) {
      if (e.kind === 'tool' || e.kind === 'tool_result') { (tools ||= []).push(e); continue }
      if (tools) { out.push(toolBox(tools)); tools = null }
      k = `${e.kind}:${e.at || ''}:${String(e.text).slice(0, 40)}`
      if (e.kind === 'text' || e.kind === 'result') out.push(bubble('ai', who, HF.md(e.text), e.at))
      else if (e.kind === 'app') out.push(bubble('me', '나 (앱에서)', e.text, e.at))
      else if (e.kind === 'user') out.push(bubble(app ? 'me' : 'me term', app ? '나' : '사용자', e.text, e.at))
      else if (e.kind === 'command') out.push(bubble(`me cmd${app ? '' : ' term'}`, app ? '나 · 명령' : '사용자 · 명령', e.text, e.at))
      else if (e.kind === 'cmdout') out.push(bubble('ai out', '명령 결과', HF.md(e.text), e.at))
      else if (e.kind === 'peer') out.push(bubble('peer', '다른 세션의 메시지', e.text, e.at))
      else out.push(h('p', { class: 'sys', 'data-k': k }, e.text))
    }
    if (tools) out.push(toolBox(tools))
    for (const p of pending) {
      const state = p.state === 'sending' ? (app ? '보내는 중…' : '보내는 중… (몇 초 걸려요)') : p.state === 'failed' ? p.error : p.via === 'app' ? (p.started ? '앱 세션으로 이어서 열고 보냈어요' : '보냈어요') : p.via === 'term' ? (p.started ? '앱 터미널로 이어 열고 보냈어요' : '터미널에 입력했어요') : '전달했어요. 답을 기다려요'
      out.push(h('div', { class: `msg me pend${p.state === 'failed' ? ' fail' : ''}` }, h('span', { class: 'who' }, app ? '나' : '나 (앱에서)'), h('div', { class: 'bub' }, p.text), h('span', { class: 'who' }, state)))
    }
    return out
  }

  function renderChat() {
    const { h } = HF
    const d = sst.data
    const el = chatShell()
    const box = $('sess-chat')
    if (!d) { termDetach(); logDetach(); box.classList.remove('chatterm'); if (HEAD) box.replaceChildren(el.head); else if (!box.contains(el.msgs)) box.replaceChildren(...(BODY ? [] : [el.head]), el.msgs, el.asks, el.form); el.head.replaceChildren(h('h2', {}, '불러오는 중…')); return }
    const x = sst.list.find((s) => s.sid === sst.sid) || {}
    const app = d.kind === 'app'
    // 앱 안 터미널에서 도는 세션은 늘 터미널 화면 그대로, 나머지는 대화(말풍선)와 입력창
    const termId = d.term || null
    // Codex 도 대화 보기가 된다 (서버가 Codex 대화 기록을 같은 모양으로 준다)
    const codex = d.agent === 'codex'
    const agy = d.agent === 'agy'
    box.classList.toggle('ag-codex', codex)
    box.classList.toggle('ag-agy', agy)
    box.classList.toggle('ag-claude', !codex && !agy)
    const where = app ? '앱 세션' : termId ? '앱 터미널에서 도는 세션' : d.kind === 'background' ? '뒤에서 도는 세션' : d.live ? `${d.app || '터미널'}에 열린 세션` : '끝난 세션'
    if (SOLO) document.title = `${short(d.title || x.title || x.name || sst.sid.slice(0, 8), 60)} — hudson-fleet`
    if (HF.changed('sess-head', [d.title, d.live, d.group, d.app, d.kind, d.folder, x.name, x.closable, d.model, d.effort, termId, d.agent, x.waiting_on, x.serving, fileCounts[sst.sid]])) {
      HF.fill(el.head,
        h('h2', {}, short(d.title || x.title || x.name || sst.sid.slice(0, 8), 60)),
        d.agent === 'shell' ? h('span', { class: 'agchip ag-shell' }, '터미널') : h('span', { class: `agchip ag-${codex ? 'codex' : agy ? 'agy' : 'claude'}` }, codex ? 'Codex' : agy ? 'Antigravity' : 'Claude Code'),
        gpill2(d.live ? (d.group === 'work' && x.waiting_on ? 'inner' : d.group) : 'closed'),
        d.live ? innerText(x).map((t) => h('span', { class: 'sub' }, t)) : null,
        d.model ? h('span', { class: 'mchip', title: '이 세션의 마지막 답을 쓴 모델 · effort' }, modelLine(d)) : null,
        h('button', { class: 'btn quiet sm', type: 'button', 'data-act': 'rename', onclick: () => renameSession(sst.sid, d.title || x.title || '', !!d.live && !termId, () => { HF.changed('sess-head', null); HF.changed('sess-list', null) }, d.agent === 'shell') }, '이름 바꾸기'),
        d.agent === 'shell' ? null : filesBtn(sst.sid, 'btn quiet sm hfiles'),
        d.workspace ? h('span', { class: 'wschip', title: `원래 폴더: ${d.workspace.origin}\n복사본: ${d.workspace.dir}` }, 'worktree') : null,
        d.folder || d.cwd || termId ? h('button', { class: 'btn quiet sm', type: 'button', 'data-act': 'diff', title: '이 세션이 바꾼 내용을 줄 단위로 보고, 줄에 메모를 달아 세션에 보내요', onclick: () => openDiff(sst.sid, d.title || x.title || '') }, '바뀐 내용') : null,
        SOLO ? null : h('button', { class: 'btn quiet sm iconbtn', type: 'button', title: '새 창으로 열기', 'aria-label': '새 창으로 열기', onclick: () => openWindow(sst.sid) }, winIcon()),
        h('span', { class: 'sub' }, `${where}${d.folder || d.cwd ? `, ${tilde(d.folder || d.cwd, st.graph?.home)}` : ''}`),
        app && (d.group === 'work' || d.group === 'wait') ? h('button', { class: 'btn quiet sm', type: 'button', 'data-act': 'host-interrupt', onclick: () => hostAct('interrupt', '멈췄어요') }, '멈추기') : null,
        // 앱 세션(정식 통로): 같은 대화를 그 에이전트 화면 그대로 앱 터미널에서 (도우미는 터미널을 닫으면 다시 정식 통로로)
        app && !HF.device ? h('button', { class: 'btn ghost sm', type: 'button', 'data-act': 'host-term', title: '같은 대화를 화면 그대로 앱 터미널에서 열어요. 도우미는 터미널을 닫으면 다시 정식 통로로 이어 가요', onclick: async () => {
          try { await HF.api('/api/host/terminal', { sid: sst.sid }); HF.toast('터미널로 열었어요'); HF.changed('sess-head', null); HF.changed('sess-list', null); sst.refresh?.() } catch (e) { HF.toast(e.message) }
        } }, '터미널로 열기') : null,
        app && !HF.device ? h('button', { class: 'btn quiet sm', type: 'button', 'data-act': 'host-stop', onclick: async () => {
          if (!(await HF.ask({ title: '이 앱 세션을 닫을까요?', body: '하던 일이 있으면 멈추고 세션을 끝내요. 대화는 남아서, 다시 보내면 같은 번호로 이어서 열어요.', ok: '세션 닫기', danger: true }))) return
          hostAct('stop', '세션을 닫았어요')
        } }, '세션 닫기') : null,
        // 밖의 터미널(Ghostty 등)·뒤에서 도는 세션도 여기서 닫는다
        d.live && !app && !termId && x.movable ? h('button', { class: 'btn ghost sm', type: 'button', 'data-act': 'move-in', title: '밖의 터미널에서 도는 이 세션을 끝내고 같은 세션을 앱 터미널에서 이어 열어요', onclick: () => moveSession({ ...x, group: d.group }) }, '앱으로 옮기기') : null,
        // 다른 Mac 의 세션(원격)은 여기서 닫거나 그 Mac 의 밖의 터미널로 옮기지 않는다 (그 Mac 에서만)
        d.live && !app && !termId && x.closable && !HF.device ? h('button', { class: 'btn quiet sm', type: 'button', 'data-act': 'sess-close', onclick: () => closeSession({ ...x, group: d.group }) }, '세션 닫기') : null,
        termId && !HEAD ? lookCtl() : null,
        termId && !HF.device ? h('button', { class: 'btn quiet sm', type: 'button', 'data-act': 'term-close', onclick: async () => {
          if (!(await HF.ask({ title: '이 터미널을 닫을까요?', body: d.agent === 'shell' ? '터미널 창을 닫을 때처럼 셸을 끝내요. 그 안에서 돌던 것도 끝나요.' : codex ? '터미널 창을 닫을 때처럼 Codex 를 끝내요. 대화는 Codex 에 남아요.' : agy ? '터미널 창을 닫을 때처럼 Antigravity 를 끝내요. 대화는 Antigravity 에 남아요.' : '터미널 창을 닫을 때처럼 Claude Code 를 끝내요. 대화는 남아서, 다시 이어 열 수 있어요.', ok: '터미널 닫기', danger: true }))) return
          try { await HF.api('/api/term/close', { id: termId }); HF.toast('터미널을 닫았어요') } catch (e) { HF.toast(e.message) }
        } }, '터미널 닫기') : null,
        termId && !HF.device ? h('button', { class: 'btn quiet sm', type: 'button', 'data-act': 'term-move', title: '앱 터미널을 닫고 같은 세션을 밖의 터미널 앱(기본 터미널·Ghostty)에서 이어 열어요', onclick: () => moveToTerminal(termId) }, '터미널로 옮기기') : null,
        !d.live && d.kind !== 'auto' && !codex && !agy ? h('button', { class: 'btn ghost sm', type: 'button', 'data-act': 'resume', title: 'Claude Code 화면 그대로 앱 터미널에서 이 세션을 이어 열어요', onclick: () => openInTerm(sst.sid) }, '터미널로 이어 열기') : null)
    }
    // 네이티브 앱의 머리줄: 머리줄·도우미 줄만
    if (HEAD) {
      termDetach()
      logDetach()
      box.classList.remove('chatterm')
      if (box.children.length !== 2 || box.firstChild !== el.head || box.lastChild !== el.help) box.replaceChildren(el.head, el.help)
      renderHelpers(el.help, d)
      return
    }
    // 앱 터미널 세션은 터미널, 나머지는 대화·입력창
    box.setAttribute('aria-live', termId ? 'off' : 'polite')
    if (termId) {
      logDetach()
      box.classList.remove('chatterm')
      const tb = termView(termId)
      if (!box.contains(tb) || box.contains(el.msgs) || !box.contains(el.help)) box.replaceChildren(el.head, el.help, tb)
      renderHelpers(el.help, d)
      return
    }
    termDetach()
    // 밖의 터미널 세션: 대화 기록을 터미널 화면에 Claude Code 처럼 (입력창은 아래 그대로, 말은 메시지로)
    // 네이티브 앱의 본문(?body)에서는 끝난 세션도 같은 터미널 모양으로 (앱 세션과 같은 생김새, 머리줄은 앱이 그림)
    const lo = FEED || outside(d) || (BODY && !d.live && d.agent !== 'shell')
    const top = BODY ? [] : [el.head]
    box.classList.toggle('chatterm', lo)
    if (lo) {
      const lt = logView(sst.sid)
      if (!box.contains(lt.box) || !box.contains(el.form) || !box.contains(el.help)) box.replaceChildren(...top, el.help, lt.box, el.asks, el.form)
      renderHelpers(el.help, d)
      renderChatBody(sst, d, lt)
      return
    }
    logDetach()
    if (!box.contains(el.msgs) || !box.contains(el.help)) box.replaceChildren(...top, el.help, el.msgs, el.asks, el.form)
    renderHelpers(el.help, d)
    renderChatBody(sst, d)
  }

  // ── 도우미: 이 세션(Claude)이 일을 맡길 다른 에이전트 세션(Codex)을 연결하고, 부탁을 카드로 보인다 ──
  // Claude 는 작업 기록 도구의 helper_ask 로 부탁하고, 앱이 도우미 터미널에 입력한 뒤 답과 만든 그림 경로를 돌려준다
  const ASK_LABEL = { queued: '차례를 기다리는 중', starting: '도우미를 띄우는 중', sent: '보냄', working: '일하는 중', waiting: '도우미가 허락을 기다려요', done: '끝남', failed: '실패', cancelled: '취소됨' }
  const askActive = (a) => !['done', 'failed', 'cancelled'].includes(a.status)
  const dismissed = new Set()
  const mmss = (sec) => `${Math.floor(sec / 60)}:${String(Math.max(0, Math.floor(sec % 60))).padStart(2, '0')}`

  function renderHelpers(box, d) {
    const { h } = HF
    const hp = d.helpers || {}
    const links = hp.links || []
    const nowS = Date.now() / 1000
    const asks = (hp.asks || []).filter((a) => askActive(a) || (!dismissed.has(a.id) && nowS - (a.done || a.created) < 900)).slice(0, 4)
    const incoming = (hp.incoming || []).filter(askActive).slice(0, 3)
    // Claude Code·Codex 세션 모두 도우미를 둘 수 있다 (Codex 는 앱이 띄운 세션이어야 도우미 도구가 붙는다: can_call)
    const canOwn = d.kind !== 'auto' && d.agent !== 'shell' && (d.live || links.length)
    const sig = JSON.stringify([d.sid, canOwn, hp.can_call, links, asks.map((a) => [a.id, a.status, a.answer, a.images, a.error, a.note]), incoming.map((a) => [a.id, a.status]), [...dismissed]])
    // 걸린 시간은 글자만 바꾼다 (통째로 다시 그리면 크게 본 그림이 작아진다)
    const times = () => { for (const t of box.querySelectorAll('[data-from]')) t.textContent = mmss((Number(t.dataset.to) || Date.now() / 1000) - Number(t.dataset.from)) }
    if (box.dataset.sig === sig) { times(); return }
    box.dataset.sig = sig
    const rows = []
    if (canOwn) {
      const chip = (l) => h('span', { class: `shchip ag-${l.agent || 'codex'}` },
        h('span', { class: `sdot g-${l.peer ? 'idle' : l.alive ? l.group : 'closed'}`, 'aria-hidden': 'true' }),
        // 다른 Mac 의 도우미 (#468): 부탁은 그 Mac 에서 처리 — 이 Mac 의 연결 창으로 고치면 이 Mac 도우미로 바뀌므로 고치기는 숨긴다 (앱의 [다른 Mac 의 도우미 연결…] 로 다시 이음)
        l.peer
          ? h('span', { title: `${l.desc ? l.desc + ' · ' : ''}부탁은 그 Mac 에서 처리하고 답·그림을 가져와요` }, `${l.role} → ${short(l.title || '다른 Mac', 34)} (다른 Mac)`)
          : l.alive
          ? h('a', { href: `#session-${l.sid}`, title: '도우미 세션 보기' }, `${l.role} → ${short(l.title || (l.agent === 'claude' ? 'Claude Code' : 'Codex'), 30)}`)
          : h('span', { title: l.desc || null }, (l.auto || l.spec) ? `${l.role} → ${l.run === 'background' ? '부탁하면 뒤에서 돌림' : `부탁하면 띄움 · ${l.once ? '부탁마다 새로' : '대화 이어 가기'}`}${l.workspace ? ' · worktree' : ''}` : `${l.role} → ${l.preset_name ? `꺼짐 (부탁하면 ${short(l.preset_name, 24)} 로 띄움)` : '꺼짐'}`),
        l.peer ? null : h('button', { class: 'shx', type: 'button', 'aria-label': `${l.role} 도우미 설정 고치기`, title: '설정 고치기 (역할·세션·띄울 방식)', onclick: () => linkHelper(d.sid, d.agent, l).then((ok) => { if (ok) box.dataset.sig = '' }) }, HF.icon('pencil', 11)),
        h('button', { class: 'shx', type: 'button', 'aria-label': `${l.role} 도우미 연결 끊기`, title: '연결 끊기', onclick: async () => {
          if (!(await HF.ask({ title: '도우미 연결을 끊을까요?', body: `"${l.role}" 도우미 연결을 끊어요. 도우미 세션은 그대로 두고, Claude 는 이 역할로 더 부탁하지 못해요.`, ok: '연결 끊기', danger: true }))) return
          try { await HF.api('/api/helper/unlink', { id: l.id }); box.dataset.sig = ''; sst.refresh() } catch (e) { HF.toast(e.message) }
        } }, '×'))
      const auto = links.filter((l) => l.auto), manual = links.filter((l) => !l.auto)
      if (auto.length) rows.push(h('div', { class: 'shrow' }, h('span', { class: 'shlabel', title: '이 세션의 도우미 구성(프리셋이나 새 세션 창에서 짠 것). 필요할 때 세션을 띄워 일을 맡겨요' }, `구성${auto[0].level ? ` (${auto[0].level + 1}단계)` : ''}`), ...auto.map(chip)))
      if (hp.parent) rows.push(h('div', { class: 'shrow' }, h('span', { class: 'shlabel' }, '위'), h('a', { href: `#session-${hp.parent.sid}` }, '부탁한 세션 보기'), h('span', { class: 'sub' }, `이 세션은 "${hp.parent.role}" 하위 · ${hp.parent.level}단계`)))
      rows.push(h('div', { class: 'shrow' }, h('span', { class: 'shlabel' }, '도우미'), ...manual.map(chip),
        h('button', { class: 'btn ghost sm', type: 'button', 'data-act': 'helper-link', onclick: () => linkHelper(d.sid, d.agent) }, '+ 도우미 연결'),
        links.length ? h('button', { class: 'btn ghost sm', type: 'button', 'data-act': 'save-structure', title: '이 세션과 붙은 도우미들을 프리셋으로 남겨요', onclick: () => saveStructure(d.sid, d.title) }, '구성 저장') : null,
        hp.can_call === false && links.length ? h('span', { class: 'sherr' }, '이 Codex 세션은 도우미 도구 없이 띄워졌어요. 터미널을 닫았다 다시 열면(앱을 다시 켜면) 부탁할 수 있어요') : null))
    }
    for (const a of asks) {
      const act = askActive(a)
      const took = h('span', { 'data-from': a.created, 'data-to': a.done || '' }, mmss((a.done || nowS) - a.created))
      const imgs = (a.images || []).map((path, i) => h('figure', { class: 'shimg' },
        h('img', { src: `/api/helper/image?id=${a.id}&i=${i}`, alt: path.split('/').pop(), loading: 'lazy', onclick: (e) => e.currentTarget.classList.toggle('big') }),
        h('figcaption', { title: path }, path.split('/').pop())))
      rows.push(h('div', { class: `shask s-${a.status}` },
        h('div', { class: 'shhead' }, h('b', {}, `${a.role} 에 부탁`), h('span', { class: `shstate s-${a.status}` }, `${ASK_LABEL[a.status] || a.status} `, took)),
        h('p', { class: 'shmsg' }, short(a.message, 220)),
        a.status === 'done' ? h('div', { class: 'shans' }, h('div', { class: 'md' }, HF.md(short(a.answer || '', 1200))), imgs.length ? h('div', { class: 'shimgs' }, imgs) : null) : null,
        a.error ? h('p', { class: 'sherr' }, a.error) : null,
        // 넘어가지 않는 까닭·입력창을 비운 일 (도우미에게 보내기 전·보낸 뒤)
        a.note && !a.error ? h('p', { class: 'sub' }, a.note) : null,
        h('div', { class: 'shacts' },
          a.helper ? h('a', { class: 'btn quiet sm', href: `#session-${a.helper}` }, '도우미 보기') : null,
          a.helper && !SOLO ? h('button', { class: 'btn quiet sm', type: 'button', title: '도우미 세션을 새 창으로 띄워 나란히 봐요', onclick: () => openWindow(a.helper) }, '같이 보기') : null,
          act ? h('button', { class: 'btn quiet sm danger-text', type: 'button', onclick: async () => { try { await HF.api('/api/helper/cancel', { id: a.id }); box.dataset.sig = ''; sst.refresh() } catch (e) { HF.toast(e.message) } } }, '부탁 취소')
            : h('button', { class: 'btn quiet sm', type: 'button', onclick: () => { dismissed.add(a.id); box.dataset.sig = ''; renderHelpers(box, d) } }, '닫기'))))
    }
    for (const a of incoming) {
      rows.push(h('div', { class: 'shin' },
        h('span', {}, h('b', {}, a.owner_title), ` 세션의 부탁을 처리 중 · ${ASK_LABEL[a.status] || a.status} `, h('span', { 'data-from': a.created }, mmss(nowS - a.created))),
        h('span', { class: 'shmsg' }, short(a.message, 120)),
        h('span', { class: 'shacts' },
          h('a', { class: 'btn quiet sm', href: `#session-${a.owner}` }, '부탁한 세션 보기'),
          h('button', { class: 'btn quiet sm danger-text', type: 'button', onclick: async () => { try { await HF.api('/api/helper/cancel', { id: a.id }); box.dataset.sig = ''; sst.refresh() } catch (e) { HF.toast(e.message) } } }, '부탁 취소'))))
    }
    box.hidden = !rows.length
    box.replaceChildren(...rows)
  }

  // ── 세션이 만들거나 고친 파일 ──
  // 칸 위 띠·대화 위쪽의 [파일 N · 미확인 M] → 창: 미확인/전체, 만듦/고침으로 나눠 보고, 누르면 앱 안에서 보기·경로·Finder.
  // 앱 안에서 보거나 열거나 [확인함]을 누르면 확인. 확인한 뒤 세션이 또 고치면 다시 미확인
  const fileCounts = {} // 세션 id → { total, unseen }
  const fileLoaded = {} // 세션 id → 마지막으로 읽은 때 (ms)
  async function loadFileCounts(sids, force = false) {
    const now = Date.now()
    await Promise.all(sids.map(async (sid) => {
      if (!force && now - (fileLoaded[sid] || 0) < 8000) return
      fileLoaded[sid] = now
      try { const r = await HF.api(`/api/session/files?sid=${encodeURIComponent(sid)}`); fileCounts[sid] = { total: r.total, unseen: r.unseen } } catch { /* 다음에 */ }
    }))
  }
  // [파일] 버튼: 확인하지 않은 파일 수만, 있으면 빨간 점과 숫자 (없으면 "파일" 만 조용히. 눌러서 전체를 볼 수 있다)
  // ── 바뀐 내용: 세션이 바꾼 것을 줄 단위로 보고, 줄에 메모를 달아 세션에 보낸다. 작업 공간이면 넣기·브랜치·버리기 ──
  // diff 를 파일 → 줄로: [{path, isNew, rows: [{t: hunk|add|del|ctx, s, n(새 줄 번호)}]}]
  function parseDiff(text) {
    const files = []
    let f = null, n = 0
    for (const line of String(text || '').split('\n')) {
      const m = line.match(/^diff --git a\/(.+?) b\/(.+)$/)
      if (m) { f = { path: m[2], isNew: false, rows: [] }; files.push(f); continue }
      if (!f) continue
      if (line.startsWith('new file mode')) { f.isNew = true; continue }
      if (/^(index |--- |\+\+\+ |similarity |rename |old mode|new mode|deleted file)/.test(line)) continue
      const hm = line.match(/^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@(.*)$/)
      if (hm) { n = Number(hm[1]); f.rows.push({ t: 'hunk', s: line }); continue }
      if (line.startsWith('+')) f.rows.push({ t: 'add', s: line.slice(1), n: n++ })
      else if (line.startsWith('-')) f.rows.push({ t: 'del', s: line.slice(1) })
      else if (line.startsWith(' ')) f.rows.push({ t: 'ctx', s: line.slice(1), n: n++ })
      else if (line.startsWith('Binary')) f.rows.push({ t: 'hunk', s: '(바이너리 파일)' })
    }
    return files
  }
  // 세션마다 상태 하나: 작업대면 오른쪽 옆 묶음에 탭으로, 아니면 창(dialog)으로
  const dsts = {}
  let ddlg = null
  async function openDiff(sid, title) {
    const { h } = HF
    const ds = (dsts[sid] ||= { sid, title, notes: [], data: null, host: null })
    if (title) ds.title = title
    ds.data = null
    if (window.HFWB?.side) {
      window.HFWB.side.open({ key: `diff:${sid}`, title: `바뀐 내용 · ${short(ds.title || sid.slice(0, 8), 18)}`, render: (host) => { ds.host = host; renderDiff(ds) }, onclose: () => { ds.host = null } })
    } else {
      if (!ddlg) {
        ddlg = h('dialog', { class: 'ask wide ddlg', 'aria-labelledby': 'ddlg-title' })
        document.body.append(ddlg)
        ddlg.addEventListener('cancel', (e) => { if (document.getElementById('ask')?.open) e.preventDefault() })
      }
      for (const x of Object.values(dsts)) if (x !== ds && x.host === ddlg) x.host = null
      ds.host = ddlg
      renderDiff(ds)
      if (!ddlg.open) ddlg.showModal()
    }
    try { ds.data = await HF.api(`/api/session/diff?sid=${encodeURIComponent(sid)}`, null, { timeout: 30000 }) } catch (e) { ds.data = { error: e.message } }
    renderDiff(ds)
  }
  function closeDiff(ds) {
    if (ds.host === ddlg) ddlg?.close()
    else window.HFWB?.side?.close(`diff:${ds.sid}`)
  }
  function renderDiff(ds) {
    const { h } = HF
    if (!ds.host) return
    const side = ds.host !== ddlg
    const d = ds.data
    const ws = d?.workspace
    const body = []
    if (!d) body.push(h('p', { class: 'sub' }, '읽는 중…'))
    else if (d.error) body.push(h('p', { class: 'rerr' }, d.error))
    else if (!d.git) body.push(h('p', { class: 'sub' }, '이 세션의 폴더가 git 저장소가 아니라 바뀐 내용을 보여 줄 수 없어요.'))
    else if (d.gone) body.push(h('p', { class: 'sub' }, 'worktree 가 이미 정리됐어요.'))
    else {
      const files = parseDiff(d.diff)
      if (!files.length) body.push(h('p', { class: 'sempty' }, ws ? '아직 바뀐 것이 없어요.' : '마지막 커밋 뒤로 바뀐 것이 없어요.'))
      if (d.truncated) body.push(h('p', { class: 'sub' }, '바뀐 내용이 많아 앞부분만 보여요.'))
      for (const f of files) {
        const fileNotes = ds.notes.filter((x) => x.file === f.path)
        body.push(h('details', { class: 'dfile', open: files.length <= 8 || null },
          h('summary', {}, h('code', {}, f.path), f.isNew ? h('span', { class: 'tlabel' }, '새 파일') : null,
            h('span', { class: 'sub' }, `+${f.rows.filter((r) => r.t === 'add').length} −${f.rows.filter((r) => r.t === 'del').length}`),
            fileNotes.length ? h('span', { class: 'tlabel warn' }, `메모 ${fileNotes.length}`) : null),
          h('div', { class: 'dlines' }, f.rows.flatMap((r) => {
            const note = r.n != null ? ds.notes.find((x) => x.file === f.path && x.line === r.n) : null
            const row = h('div', { class: `dline d-${r.t}${r.n != null ? ' can' : ''}`, title: r.n != null ? '눌러서 이 줄에 메모 달기' : null, onclick: r.n == null ? null : () => noteLine(ds, f.path, r.n, r.s) },
              h('span', { class: 'dno' }, r.n ?? ''), h('span', { class: 'dsign' }, r.t === 'add' ? '+' : r.t === 'del' ? '−' : ''), h('span', { class: 'dtext' }, r.s || ' '))
            return note ? [row, h('div', { class: 'dnote' }, h('b', {}, '메모'), h('span', {}, note.text), h('button', { class: 'btn quiet sm', type: 'button', onclick: () => { ds.notes = ds.notes.filter((x) => x !== note); renderDiff(ds) } }, '빼기'))] : row
          }))))
      }
    }
    const notes = ds.notes.length
    const wsAct = (label, action, confirm, cls = 'btn ghost') => h('button', { class: cls, type: 'button', onclick: async () => {
      if (confirm && !(await HF.ask(confirm))) return
      try {
        const r = await HF.api('/api/session/workspace', { sid: ds.sid, action })
        HF.toast(action === 'merge' ? (r.files?.length ? `원래 폴더에 넣었어요 (${r.files.length}개 파일, 커밋은 안 했어요)` : '넣을 바뀐 것이 없어요') : action === 'keep' ? `브랜치로 남겼어요: ${r.branch}` : 'worktree 를 버렸어요')
        if (action === 'discard') { closeDiff(ds); return }
      } catch (e) { HF.toast(e.message) }
    } }, label)
    HF.fill(ds.host, h('div', { class: `ask-form${side ? ' dside' : ''}` },
      h('div', { class: 'dhead' }, h('h2', { id: side ? null : 'ddlg-title' }, `바뀐 내용${ds.title ? ` — ${short(ds.title, 40)}` : ''}`),
        h('button', { class: 'btn quiet sm', type: 'button', onclick: () => openDiff(ds.sid, ds.title) }, '새로 읽기')),
      h('p', { class: 'sub' }, ws ? `worktree 에서 바꾼 것 (만들 때 모습과 비교). 원래 폴더: ${HF.tilde(ws.origin)}` : d?.top ? `${HF.tilde(d.top)} · 마지막 커밋과 지금의 차이` : ''),
      h('div', { class: 'dbody' }, body),
      h('div', { class: 'ask-acts dacts' },
        ws ? wsAct('버리기', 'discard', { title: 'worktree 를 버릴까요?', body: '이 세션을 닫고 worktree 를 지워요. 원래 폴더는 그대로예요. 남기고 싶은 게 있으면 먼저 브랜치로 남겨요.', ok: '버리기', danger: true }, 'btn quiet danger-text') : null,
        ws ? wsAct('브랜치로 남기기', 'keep', null) : null,
        ws ? wsAct('원래 폴더에 넣기', 'merge', { title: '바뀐 내용을 원래 폴더에 넣을까요?', body: `${HF.tilde(ws.origin)} 에 그대로 적용해요 (커밋은 하지 않아요). 그사이 원래 폴더에서 같은 곳이 바뀌었으면 아무것도 넣지 않고 알려 줘요.`, ok: '넣기' }) : null,
        h('span', { class: 'grow' }),
        h('button', { class: 'btn ghost', type: 'button', onclick: () => closeDiff(ds) }, '닫기'),
        h('button', { class: 'btn', type: 'button', disabled: !notes || null, 'data-primary': notes ? '1' : null, onclick: () => sendNotes(ds) }, notes ? `메모 ${notes}개를 세션에 보내기` : '줄을 눌러 메모 달기'))))
  }
  async function noteLine(ds, file, line, text) {
    const cur = ds.notes.find((x) => x.file === file && x.line === line)
    const r = await HF.ask({ title: `${file}:${line} 에 메모`, body: text ? `"${short(text.trim(), 80)}"` : '', ok: '달기', fields: [{ label: '메모', value: cur?.text || '', multiline: true, rows: 3, placeholder: '예: 여기 이름을 더 알기 쉽게 바꿔 줘' }] })
    if (!r) return
    const t = r[0].trim()
    ds.notes = ds.notes.filter((x) => x !== cur)
    if (t) ds.notes.push({ file, line, text: t, code: (text || '').trim() })
    renderDiff(ds)
  }
  async function sendNotes(ds) {
    if (!ds.notes.length) return
    const lines = ds.notes.map((x) => `- ${x.file}:${x.line}${x.code ? ` (\`${short(x.code, 60)}\`)` : ''} — ${x.text}`)
    const text = `바뀐 내용을 검토하고 남긴 메모예요. 각 줄에 맞게 고쳐 주세요:\n${lines.join('\n')}`
    try {
      await HF.api('/api/session/say', { sid: ds.sid, text })
      HF.toast(`메모 ${ds.notes.length}개를 세션에 보냈어요`)
      ds.notes = []
      renderDiff(ds)
    } catch (e) { HF.toast(e.message) }
  }

  function filesBtn(sid, cls) {
    const c = fileCounts[sid]
    if (!c?.total) return null
    const label = c.unseen ? `확인하지 않은 파일 ${c.unseen}개 (전체 ${c.total}개) — 눌러서 보기` : `이 세션이 만들거나 고친 파일 ${c.total}개 (모두 확인함)`
    return HF.h('button', { class: `${cls}${c.unseen ? ' has-unseen' : ''}`, type: 'button', title: label, 'aria-label': label, 'data-act': 'files', 'data-total': c.total, 'data-unseen': c.unseen || 0, onclick: () => openFiles(sid) },
      c.unseen ? HF.h('span', { class: 'fdot-red', 'aria-hidden': 'true' }) : null,
      '파일',
      c.unseen ? HF.h('span', { class: 'fbadge' }, String(c.unseen)) : null)
  }
  // justSeen: 이 창에서 방금 확인한 파일 (미확인 칸에서 보자마자 사라지지 않게, 칸을 바꾸거나 창을 다시 열 때까지 둔다)
  const fst = { sid: null, files: [], tab: 'unseen', kind: 'all', pick: null, dlg: null, justSeen: new Set(), q: '' }
  async function openFiles(sid) {
    const { h } = HF
    if (!fst.dlg) {
      fst.dlg = h('dialog', { class: 'ask fdlg', 'aria-labelledby': 'fdlg-title', onclose: () => { fst.sid = null } })
      document.body.append(fst.dlg)
    }
    if (fst.sid !== sid) fst.q = ''
    fst.sid = sid
    fst.pick = null
    fst.justSeen = new Set()
    await reloadFiles()
    fst.tab = fileCounts[sid]?.unseen ? 'unseen' : 'all'
    renderFiles()
    if (!fst.dlg.open) fst.dlg.showModal()
  }
  async function reloadFiles() {
    try {
      const r = await HF.api(`/api/session/files?sid=${encodeURIComponent(fst.sid)}`)
      fst.files = r.files
      fileCounts[fst.sid] = { total: r.total, unseen: r.unseen }
      fileLoaded[fst.sid] = Date.now()
    } catch (e) { HF.toast(e.message) }
  }
  // 긴 폴더 경로는 앞을 줄여 끝(가까운 폴더)이 보이게: …/project/src/docs
  const shortDir = (d, n = 52) => { const t = HF.tilde(d); if (t.length <= n) return t; const parts = t.split('/'); let out = ''; for (let i = parts.length - 1; i >= 0; i--) { const next = `${parts[i]}${out ? `/${out}` : ''}`; if (next.length + 2 > n) break; out = next } return `…/${out || parts[parts.length - 1]}` }
  async function markFiles(paths, keep = true) {
    try { await HF.api('/api/session/files/seen', { sid: fst.sid, paths }) } catch (e) { HF.toast(e.message); return }
    for (const f of fst.files) if ((!paths || paths.includes(f.path)) && !f.seen) { f.seen = true; if (keep) fst.justSeen.add(f.path) }
    fileCounts[fst.sid] = { total: fst.files.length, unseen: fst.files.filter((f) => f.exists && !f.seen).length }
    HF.changed('sess-head', null)
    for (const p of lay.els || []) p.barSig = ''
    if (multi()) renderGrid()
    else renderChat()
  }
  async function openFile(f, how) {
    try { await HF.api('/api/session/file/open', { sid: fst.sid, path: f.path, how }) } catch (e) { HF.toast(e.message); return }
    if (how === 'app' && !f.seen) markFiles([f.path]).then(renderFiles)
  }
  function renderFiles() {
    const { h } = HF
    const all = fst.files
    const unseen = all.filter((f) => f.exists && !f.seen)
    const words = fst.q.toLowerCase().split(/\s+/).filter(Boolean)
    const base = (fst.tab === 'unseen' ? all.filter((f) => f.exists && (!f.seen || fst.justSeen.has(f.path))) : all)
      .filter((f) => words.every((w) => f.path.toLowerCase().includes(w)))
    const list = fst.kind === 'all' ? base : base.filter((f) => f.kind === fst.kind)
    const nNew = base.filter((f) => f.kind === 'new').length
    const tab = (k, label) => h('button', { type: 'button', role: 'tab', class: `art-tab${fst.tab === k ? ' on' : ''}`, 'aria-selected': String(fst.tab === k), onclick: () => { fst.tab = k; fst.justSeen = new Set(); renderFiles() } }, label)
    const seg = (k, label) => h('button', { type: 'button', class: fst.kind === k ? 'on' : null, 'aria-pressed': String(fst.kind === k), onclick: () => { fst.kind = k; renderFiles() } }, label)
    const pick = all.find((f) => f.path === fst.pick) || null
    const when = (f) => (f.at ? HF.when(Math.floor(Date.parse(f.at) / 1000)) : '')
    const row = (f) => h('li', { class: `frow${f.path === fst.pick ? ' on' : ''}${f.exists ? '' : ' gone'}` },
      h('button', { type: 'button', class: 'fmain', title: f.path, onclick: () => {
        fst.pick = f.path
        if (f.exists && !f.seen) markFiles([f.path]).then(renderFiles)
        else renderFiles()
      } },
        h('span', { class: 'fline' },
          f.exists && !f.seen ? h('span', { class: 'fdot', title: '미확인' }) : null,
          h('b', { class: 'fname' }, f.name || f.path)),
        h('span', { class: 'fdir', title: f.dir }, shortDir(f.dir)),
        h('span', { class: 'fmeta' },
          h('span', { class: `fkind k-${f.kind}` }, f.kind === 'new' ? '만듦' : '고침'),
          f.src === 'folder' ? h('span', { class: 'fkind k-folder', title: '파일 도구가 아니라 명령 등으로 바뀐 파일: 이 세션이 일하는 동안 그 폴더에서 바뀐 것이라 같은 폴더의 다른 작업이 섞일 수 있어요' }, '폴더에서 찾음') : null,
          f.exists ? null : h('span', { class: 'fkind k-gone' }, '지금 없음'),
          [when(f), f.size != null ? HF.bytes(f.size) : ''].filter(Boolean).join(' · '))),
      h('span', { class: 'facts' },
        h('button', { class: 'btn ghost sm', type: 'button', title: '그 파일이 있는 폴더를 Finder 에서 열고 파일을 골라 둬요', onclick: () => openFile(f, 'finder') }, 'Finder'),
        f.exists ? h('button', { class: 'btn ghost sm', type: 'button', onclick: () => openFile(f, 'app') }, '열기') : null))
    const side = pick
      ? h('div', { class: 'fview' },
          h('div', { class: 'art-head' },
            h('code', {}, HF.tilde(pick.path)),
            h('button', { class: 'btn ghost sm', type: 'button', title: '경로 복사', onclick: (e) => copyText(pick.path, e.currentTarget) }, '경로 복사'),
            h('span', { class: 'art-actions' },
              h('button', { class: 'btn ghost sm', type: 'button', onclick: () => openFile(pick, 'finder') }, 'Finder 에서 보기'),
              pick.exists ? h('button', { class: 'btn ghost sm', type: 'button', onclick: () => openFile(pick, 'app') }, '기본 앱으로 열기') : null)),
          pick.exists
            ? HF.preview(pick.type, `/api/session/file?sid=${encodeURIComponent(fst.sid)}&path=${encodeURIComponent(pick.path)}`, pick.name)
            : h('p', { class: 'sub art-none' }, '이 파일은 지금 없어요 (지워졌거나 옮겨졌어요). [Finder 에서 보기] 로 남은 폴더를 열 수 있어요.'))
      : h('div', { class: 'fview fempty' }, h('p', { class: 'sub' }, list.length ? '왼쪽에서 파일을 고르면 여기서 보여요.' : ''))
    HF.fill(fst.dlg,
      h('div', { class: 'fhead' },
        h('h2', { id: 'fdlg-title' }, '이 세션이 만들거나 고친 파일'),
        h('button', { class: 'btn quiet sm', type: 'button', onclick: () => reloadFiles().then(renderFiles) }, '새로 읽기'),
        h('button', { class: 'pbtn fclose', type: 'button', 'aria-label': '닫기', onclick: () => fst.dlg.close() }, HF.icon('x', 13))),
      h('div', { class: 'fbar' },
        h('div', { class: 'art-tabs', role: 'tablist' }, tab('unseen', `미확인 ${unseen.length}`), tab('all', `전체 ${all.length}`)),
        h('div', { class: 'fseg', role: 'group', 'aria-label': '종류' }, seg('all', `모두 ${base.length}`), seg('new', `만듦 ${nNew}`), seg('edit', `고침 ${base.length - nNew}`)),
        h('input', { class: 'fsearch', type: 'search', placeholder: '이름·경로로 찾기', 'aria-label': '파일 찾기', value: fst.q, oninput: (e) => {
          fst.q = e.target.value
          renderFiles()
          const el = fst.dlg.querySelector('.fsearch')
          if (el) { el.focus(); el.setSelectionRange(el.value.length, el.value.length) }
        } }),
        fst.tab === 'unseen' && unseen.length ? h('button', { class: 'btn ghost sm', type: 'button', onclick: () => { fst.justSeen = new Set(); markFiles(unseen.map((f) => f.path), false).then(renderFiles) } }, '모두 확인함') : null),
      h('div', { class: 'fbody' },
        list.length
          ? h('ul', { class: 'flist' }, list.map(row))
          : h('p', { class: 'sub fnone' }, words.length ? '찾는 파일이 없어요.' : fst.tab === 'unseen' ? '확인하지 않은 파일이 없어요.' : '이 세션이 만들거나 고친 파일이 없어요.'),
        side))
  }
  function copyText(text, btn) {
    navigator.clipboard?.writeText(text).then(() => { const t = btn.textContent; btn.textContent = '복사했어요'; setTimeout(() => { btn.textContent = t }, 1200) }).catch(() => HF.toast(text))
  }

  // [+ 도우미 연결]: 열린 앱 터미널 세션(Claude Code·Codex)을 고르거나, 꺼져 있을 때 띄울 방식(직접 정하기·프리셋에서 가져오기)을 역할 이름과 함께.
  // 띄울 방식은 연결에 직접 담긴다 (프리셋을 고쳐도 이 연결은 그대로). 연결(l)을 주면 그 설정을 고친다 (✎)
  async function linkHelper(owner, ownerAgent, l = null) {
    const AG = { claude: 'Claude Code', codex: 'Codex', agy: 'Antigravity' }
    const me = AG[ownerAgent] || 'Claude Code'
    const presets = await loadPresets()
    const agents = await loadAgents()
    const open = sst.list.filter((x) => x.live && x.term && x.sid !== owner && x.agent !== 'shell')
    // 다른 에이전트를 먼저 (Claude → Codex, Codex → Claude 가 흔한 짝)
    const other = (x) => ((x.agent || 'claude') === (ownerAgent || 'claude') ? 1 : 0)
    open.sort((a, b) => other(a) - other(b))
    presets.sort((a, b) => other(a) - other(b))
    // 고칠 때: 지금 도우미 세션이 꺼져 있어도 고르기에 남겨 둔다 (그대로 두면 다음 부탁 때 담아 둔 방식으로 다시 띄움)
    const gone = l?.sid && !open.some((x) => x.sid === l.sid) ? [{ value: l.sid, label: `${short(l.title || l.sid.slice(0, 8), 40)} · 지금 꺼져 있음` }] : []
    const spec = l?.spec || null
    const ways = [
      { value: '', label: '띄우지 않음 (고른 세션만 씀)' },
      ...(spec ? [{ value: 'keep', label: `지금 방식 그대로 — ${presetLine(spec, agentOpts(agents))} · ${relLine(spec)}` }] : []),
      { value: 'new', label: spec ? '지금 방식을 고치기…' : '직접 정하기… (에이전트·모델·권한·관계)' },
      ...presets.map((p) => ({ value: `p:${p.id}`, label: `프리셋 "${p.name}" 에서 가져와 정하기… · ${AG[p.agent] || p.agent}${p.helpers?.length ? ` · 도우미 ${countNodes(p.helpers)}` : ''}` })),
    ]
    const r = await HF.ask({
      title: l ? `"${l.role}" 도우미 설정 고치기` : '도우미 연결', wide: true, ok: l ? '다음' : '다음',
      body: l ? `역할 이름, 도우미 세션, 꺼져 있을 때 띄울 방식을 바꿔요. 지금 도는 부탁은 그대로 이어지고, 바꾼 설정은 다음 부탁부터 써요.` : `이 세션(${me})이 일을 맡길 도우미를 붙여요. 열린 세션을 고르거나, 부탁할 때 띄울 방식을 정해요. ${me} 는 역할에 맞는 일을 그 도우미에게 부탁하고, 앱이 답(Codex 가 그림을 만들면 그 파일 경로도)을 돌려줘요.`,
      fields: [
        { label: `역할 이름 (${me} 에게 보여요)`, value: l?.role || '', placeholder: ownerAgent === 'codex' ? '예: 코드 리뷰' : '예: 그림 그리기' },
        { label: '도우미 세션', options: [{ value: '', label: open.length ? '열린 세션을 쓰지 않음 (부탁할 때 아래 방식으로 띄움)' : '앱 터미널에 열린 다른 세션이 없어요 (부탁할 때 아래 방식으로 띄움)' }, ...gone, ...open.map((x) => ({ value: x.sid, label: `${short(x.title || x.sid.slice(0, 8), 40)} · ${AG[x.agent || 'claude']} · ${lastDir(x.cwd)}` }))], value: l ? l.sid || '' : open[0]?.sid || '' },
        { label: '꺼져 있을 때 띄울 방식', options: ways, value: spec ? 'keep' : l?.preset ? `p:${l.preset}` : open.length ? '' : 'new',
          note: '도우미 세션이 꺼져 있거나 고르지 않았으면, 부탁할 때 이 방식으로 이 세션의 폴더에 띄워요. "정하기…" 를 고르면 다음 창에서 에이전트·모델·권한과 보이게/뒤에서, 대화 이어 가기/부탁마다 새로를 정해요.' },
        { label: '부탁 하나 기다리는 시간', options: WAIT_OPTS, value: String(l?.wait || l?.wait_min || 30),
          note: '도우미에게 보낸 뒤 이만큼 지나도 끝나지 않으면 기다리기를 그만둬요(도우미는 하던 일을 계속해요). 차례를 기다리는 시간은 따로 재요. 그림 여러 장처럼 오래 걸리는 일이면 늘려요.' },
      ],
    })
    if (!r) return false
    const [role, sid, way, waitStr] = r
    const wait_min = Number(waitStr) || 30
    let next = spec, preset = null
    if (way === '') next = null
    else if (way === 'new' || way.startsWith('p:')) {
      const from = way.startsWith('p:') ? presets.find((p) => p.id === way.slice(2)) : null
      const base = from ? { ...cloneTree(from), name: role } : { ...(spec || {}), name: role }
      next = await editNode(base, agents, { title: `"${role || '도우미'}" 띄울 방식`, ok: l ? '저장' : '연결', presets, wait: false })
      if (!next) return false
      preset = from?.id || null
    }
    try {
      if (next) next = { ...next, wait_min: null }
      await HF.api('/api/helper/link', { id: l?.id || null, owner, role, sid: sid || null, preset, spec: next, wait_min: wait_min === 30 ? null : wait_min })
      HF.toast(l ? '도우미 설정을 고쳤어요' : '도우미를 연결했어요')
      sst.refresh()
      return true
    } catch (e) { HF.toast(e.message); return false }
  }

  // [구성 저장]: 이 세션과 붙은 도우미들(그 아래 도우미까지)을 프리셋으로 남긴다
  async function saveStructure(sid, title) {
    const r = await HF.ask({ title: '구성 저장', ok: '저장', body: '이 세션의 일하는 방식과 지금 붙은 도우미들(도우미 세션에 붙은 도우미까지)을 프리셋으로 남겨요. 다음에 [새 세션] 에서 이 프리셋을 고르면 같은 구조로 시작해요.', fields: [{ label: '이름', value: title ? `${short(title, 30)} 구성` : '', placeholder: '예: 개발 팀' }] })
    if (!r) return
    try { await HF.api('/api/preset/from-session', { sid, name: r[0] }); HF.toast('구성을 프리셋으로 남겼어요 (프리셋 화면에서 볼 수 있어요)') } catch (e) { HF.toast(e.message) }
  }


  // 대화 칸의 말 목록·묻는 것·입력창 (한 칸 보기와 여러 칸의 대화 모드가 같이 쓴다)
  function renderChatBody(c, d, lt = null) {
    const { h } = HF
    const el = c.el
    const app = d.kind === 'app'
    // 앱에서 보낸 말이 대화 기록에 나타나면 기다리던 말풍선은 지운다
    const pend = (sst.pending[c.sid] || []).filter((p) => {
      if (p.state === 'failed') return Date.now() - p.at < 60000
      const shown = d.events.some((e) => (e.kind === 'app' || e.kind === 'user' || e.kind === 'command') && e.text.trim() === p.text.trim())
      return !shown && Date.now() - p.at < 180000
    })
    sst.pending[c.sid] = pend
    const sig = JSON.stringify([d.events, pend, app])
    if (lt) lt.render(d, pend)
    else if (sig !== c.sig && !HF.selecting(el.msgs)) {
      c.sig = sig
      const stick = c.stick
      const msgs = el.msgs
      const open = {}
      for (const x of msgs.querySelectorAll('details[data-k]')) open[x.dataset.k] = x.open
      // 읽던 자리: 맨 위에 걸친 줄과 그 줄의 위치 (앞쪽 기록이 밀려나도 같은 줄을 같은 자리에)
      let anchor = null
      if (!stick) {
        const top = msgs.getBoundingClientRect().top
        const row = [...msgs.children].find((r) => r.dataset.k && r.getBoundingClientRect().bottom > top)
        if (row) anchor = { k: row.dataset.k, off: row.getBoundingClientRect().top - top }
      }
      msgs.replaceChildren(...(d.events.length || pend.length ? msgRows(d.events, pend, app, d.agent === 'codex' ? 'Codex' : d.agent === 'agy' ? 'Antigravity' : 'Claude') : [h('p', { class: 'sempty' }, app ? '앱 세션이 준비됐어요. 아래에 말이나 / 명령을 적어 보세요.' : d.codex_error ? `Codex 대화 기록을 읽지 못했어요: ${d.codex_error}` : '아직 대화가 없어요.')]))
      for (const x of msgs.querySelectorAll('details[data-k]')) if (x.dataset.k in open) x.open = open[x.dataset.k]
      if (stick) msgs.scrollTop = msgs.scrollHeight
      else if (anchor) {
        const row = [...msgs.children].find((r) => r.dataset.k === anchor.k)
        if (row) msgs.scrollTop += row.getBoundingClientRect().top - msgs.getBoundingClientRect().top - anchor.off
      }
    }
    renderAsks(c, d)
    const can = d.kind !== 'auto'
    el.ta.disabled = !can
    el.btn.disabled = !can
    el.opts.hidden = !can || d.live
    if (acCan(c)) loadCmds(c, c.sid)
    el.model.options[0].textContent = d.model ? `그대로 (${modelName(d.model)})` : '그대로'
    el.effort.options[0].textContent = d.effort ? `그대로 (${d.effort})` : '그대로'
    const err = d.host?.error || d.host_error
    el.hint.textContent = !can ? '다른 프로그램이 띄운 자동 호출 세션이라 말을 걸 수 없어요.'
      : app ? `앱 세션이에요. 입력창에 친 것처럼 사람의 말로 가요. 허락이 필요한 일은 이 위에 카드로 물어요. / 를 치면 명령을 골라요 (모델 /model, effort /effort, 정리 /compact 등).${err ? ` 마지막 오류: ${err}` : ''}`
      : d.live ? `열린 세션이라 메시지로 보내요 (몇 초). ${d.group === 'work' ? '지금 일하는 중이라 이 일을 마친 뒤 받아요. ' : ''}받는 세션은 동료 세션의 요청으로 받아 자기 권한 안에서 처리해요. 모델·effort 는 밖에서 바꿀 수 없어 그 세션 창에서 /model, /effort 로 바꿔요.`
        : `끝난 세션이에요. 보내면 같은 번호를 앱 터미널로 이어 열고 그 말을 보내요 (/ 명령도 돼요). 모델·effort 를 고르면 그걸로 열어요.${err ? ` 지난 앱 세션 오류: ${err}` : ''}`
  }

  // ── 앱 세션이 묻는 것: 허락 카드와 보기 질문 ──
  const ASK_TITLE = {
    Bash: '이 명령을 실행해도 될까요?', Write: '이 파일을 써도 될까요?', Edit: '이 파일을 고쳐도 될까요?', MultiEdit: '이 파일을 고쳐도 될까요?',
    NotebookEdit: '이 노트북을 고쳐도 될까요?', WebFetch: '이 주소를 열어도 될까요?', WebSearch: '웹에서 검색해도 될까요?',
  }
  const cutLines = (t, n) => { const l = String(t ?? '').split('\n'); return l.length > n ? `${l.slice(0, n).join('\n')}\n… (${l.length - n}줄 더)` : l.join('\n') }

  function askBody(a) {
    const { h } = HF
    const i = a.input || {}
    const path = (f) => h('p', { class: 'saskpath' }, tilde(f || '', st.graph?.home))
    const pre = (t) => h('pre', { class: 'saskpre' }, t)
    const diff = (o, n) => h('pre', { class: 'saskpre' }, cutLines(o, 12).split('\n').map((l) => h('span', { class: 'a-del' }, `- ${l}\n`)), cutLines(n, 12).split('\n').map((l) => h('span', { class: 'a-add' }, `+ ${l}\n`)))
    if (a.tool === 'Bash') return [pre(i.command || ''), i.description ? h('p', { class: 'sub' }, i.description) : null]
    if (a.tool === 'Write') return [path(i.file_path), pre(cutLines(i.content, 24))]
    if (a.tool === 'Edit') return [path(i.file_path), diff(i.old_string, i.new_string)]
    if (a.tool === 'MultiEdit') return [path(i.file_path), ...(i.edits || []).slice(0, 4).map((e) => diff(e.old_string, e.new_string))]
    if (a.tool === 'WebFetch') return [path(i.url), i.prompt ? h('p', { class: 'sub' }, short(i.prompt, 200)) : null]
    if (a.tool === 'WebSearch') return [pre(i.query || '')]
    return [pre(short(JSON.stringify(i, null, 2), 1500))]
  }

  function askCard(c, a) {
    const { h } = HF
    const card = h('div', { class: 'sask' })
    const busy = (on) => card.querySelectorAll('button, input').forEach((b) => { b.disabled = on })
    const send = async (reply, extra, done) => {
      busy(true)
      try {
        await HF.api('/api/host/answer', { sid: c.sid, id: a.id, reply, ...extra })
        HF.toast(done)
        if (c.data?.host?.asks) c.data.host.asks = c.data.host.asks.filter((x) => x.id !== a.id)
        c.askSig = null
        c.rerender()
      } catch (e) { busy(false); HF.toast(e.message) }
    }
    if (a.question) {
      // 보기 질문: 질문마다 보기를 고르거나 직접 적는다
      const qs = a.input?.questions || []
      const picked = qs.map(() => new Set())
      const others = qs.map((q, qi) => h('input', { type: 'text', class: 'saskmsg', id: `sask-${a.id}-o${qi}`, placeholder: '다른 답 (직접 적기)', 'aria-label': `${q.question} 다른 답`, oninput: () => sync() }))
      const ok = h('button', { class: 'btn sm', type: 'button', disabled: true, onclick: () => {
        const answers = {}
        qs.forEach((q, qi) => {
          const mine = others[qi].value.trim()
          const sel = [...picked[qi]]
          answers[q.question] = q.multiSelect ? [...sel, ...(mine ? [mine] : [])].join(', ') : mine || sel[0] || ''
        })
        send('answers', { answers }, '답을 보냈어요')
      } }, '답 보내기')
      const sync = () => { ok.disabled = !qs.every((q, qi) => picked[qi].size || others[qi].value.trim()) }
      card.append(h('p', { class: 'sasktitle' }, 'Claude 가 묻고 있어요'),
        ...qs.map((q, qi) => h('div', { class: 'saskq' },
          h('p', { class: 'saskqt' }, q.header ? h('span', { class: 'saskchip' }, q.header) : null, q.question, q.multiSelect ? h('span', { class: 'sub' }, ' (여럿 고를 수 있어요)') : null),
          h('div', { class: 'saskopts' }, (q.options || []).map((o) => {
            const b = h('button', { class: 'saskopt', type: 'button', 'aria-pressed': 'false', title: o.description || '', onclick: () => {
              const set = picked[qi]
              if (set.has(o.label)) set.delete(o.label)
              else { if (!q.multiSelect) { set.clear(); b.parentNode.querySelectorAll('.saskopt').forEach((x) => x.setAttribute('aria-pressed', 'false')) } set.add(o.label) }
              b.setAttribute('aria-pressed', String(set.has(o.label)))
              sync()
            } }, h('b', {}, o.label), o.description ? h('span', {}, o.description) : null)
            return b
          })),
          others[qi])),
        h('div', { class: 'saskacts' }, ok, h('button', { class: 'btn ghost sm', type: 'button', onclick: () => send('deny', { message: '답하지 않았어요' }, '답하지 않고 넘겼어요') }, '답하지 않기')))
      return card
    }
    const msg = h('input', { type: 'text', class: 'saskmsg', id: `sask-${a.id}-m`, placeholder: '거절할 때 할 말 (선택, 예: 대신 이렇게 해 줘)', 'aria-label': '거절할 때 할 말' })
    // DOM append 는 null 을 글자로 넣으므로 빈 것은 뺀다
    card.append(...[h('p', { class: 'sasktitle' }, ASK_TITLE[a.tool] || `${a.tool} 도구를 써도 될까요?`),
      ...askBody(a),
      a.blocked_path && !['Write', 'Edit', 'MultiEdit'].includes(a.tool) ? h('p', { class: 'sub' }, `대상: ${tilde(a.blocked_path, st.graph?.home)}`) : null,
      h('div', { class: 'saskacts' },
        h('button', { class: 'btn sm', type: 'button', onclick: () => send('allow', {}, '허락했어요') }, '허락'),
        a.session_edits ? h('button', { class: 'btn ghost sm', type: 'button', title: '이 세션이 끝날 때까지 이 폴더 안의 파일 만들기·고치기(파일에 쓰는 명령 포함)는 묻지 않아요. 설정 파일은 바꾸지 않아요.', onclick: () => send('allow_edits', {}, '허락했어요. 이 세션이 끝날 때까지 파일 고치기는 묻지 않아요') }, '이 세션 동안 파일 고치기 허락') : null,
        h('button', { class: 'btn ghost sm', type: 'button', onclick: () => send('deny', { message: msg.value }, '거절했어요') }, '거절')),
      msg].filter(Boolean))
    return card
  }

  function renderAsks(c, d) {
    const el = c.el
    const list = d.kind === 'app' ? d.host?.asks || [] : []
    const sig = JSON.stringify(list.map((a) => a.id))
    if (sig === c.askSig) return
    c.askSig = sig
    el.asks.hidden = !list.length
    el.asks.replaceChildren(...list.map((a) => askCard(c, a)))
    // 카드만큼 대화 칸이 줄어드니, 맨 아래를 보고 있었으면 계속 맨 아래로
    if (c.stick) el.msgs.scrollTop = el.msgs.scrollHeight
  }

  // ── 앱 안 터미널 (xterm.js ↔ 서버 웹소켓 ↔ 가상 터미널) ──
  // mkTerm 은 터미널 화면 하나를 만든다. 한 칸 보기는 대화 칸 자리에 하나(tv), 여러 칸 보기는 칸마다 하나씩 붙인다.
  // 세션이나 보기를 바꾸면 떼고(터미널은 서버에서 계속 돈다), 다시 붙이면 지난 화면부터 이어 보인다
  let tv = null
  function termView(id) {
    if (tv?.id === id) return tv.box
    termDetach()
    tv = mkTerm(id, { focus: true })
    return tv.box
  }
  function termDetach() {
    if (!tv) return
    tv.dispose()
    tv = null
  }
  // ── 터미널 글자 모양: 글꼴·크기·줄 간격·바탕을 마음대로 (설정 → 터미널 글자, 세션 화면 위쪽) ──
  // 고정폭 터미널은 한글 한 글자에 영문 두 칸을 주는데 한글 글꼴은 보통 그보다 좁아 "말 풍 선"처럼 띄어 보인다.
  // 그래서 고른 한글 글꼴을 크게(size-adjust, 기본 120%) 찍는 글꼴을 그때그때 만들어 영문 글꼴 뒤에 둔다 (faceCss).
  // 대화창처럼(편법): xterm 은 칸을 맞추려고 글자마다 간격(letter-spacing)을 넣는데, 입력창 위의 줄만 이 간격을 풀고
  // 고른 글꼴로 찍어 글이 자연스럽게 흐르게 한다 (style.css 의 .hf-free). 입력창 줄과 그 아래, 입력창을 못 찾는 화면(메뉴·/config 등),
  // 선·블록 글자 줄은 칸을 그대로 둬 커서·고르기가 어긋나지 않게. 고른 값은 이 창에 기억 (localStorage hfterm)
  const KO_DEFAULT = { family: 'Apple SD Gothic Neo', ps: 'AppleSDGothicNeo-Regular', bold: 'AppleSDGothicNeo-Bold' }
  const LOOK = { size: 15, gap: 1.4, light: false, font: 'mono', en: null, ko: null, koPct: 120, flow: null }
  const GAPS = [['좁게', 1.15], ['보통', 1.4], ['넓게', 1.6]]
  const DARK = { background: '#141517', foreground: '#eceef1', cursor: '#eceef1', selectionBackground: '#3a3f47' }
  // 밝은 바탕: 대화 보기처럼 흰 바탕에 진한 글자. Claude Code 가 어두운 바탕 색으로 그린 글자도 읽히게 대비를 4.5 이상으로 맞춘다
  const LIGHT = {
    background: '#ffffff', foreground: '#1d1f23', cursor: '#1d1f23', cursorAccent: '#ffffff', selectionBackground: '#cfdcf5',
    black: '#1d1f23', red: '#c4302b', green: '#1e7f3c', yellow: '#8a6400', blue: '#1f5eff', magenta: '#9c27b0', cyan: '#0b7f8a', white: '#6b7078',
    brightBlack: '#5f646b', brightRed: '#d9362f', brightGreen: '#23903f', brightYellow: '#9a7000', brightBlue: '#2c6bff', brightMagenta: '#ad3fc1', brightCyan: '#0e8f9b', brightWhite: '#3c4043',
  }
  const terms = new Set() // 지금 붙어 있는 터미널 화면 (글자 모양을 바꾸면 모두에 적용)
  const fontObj = (v) => (v && typeof v.family === 'string' && v.family.trim() ? { family: v.family.trim(), ps: typeof v.ps === 'string' ? v.ps : null, bold: typeof v.bold === 'string' ? v.bold : null } : null)
  function termLook() {
    let v = {}
    try { v = JSON.parse(localStorage.getItem('hfterm') || '{}') || {} } catch { /* 기본값 */ }
    const size = Math.min(22, Math.max(11, Number(v.size) || LOOK.size))
    const gap = GAPS.some(([, g]) => g === v.gap) ? v.gap : LOOK.gap
    const koPct = Math.min(150, Math.max(80, Math.round((Number(v.koPct) || LOOK.koPct) / 5) * 5))
    return { size, gap, light: v.light === true, font: v.font === 'chat' ? 'chat' : 'mono', en: fontObj(v.en), ko: fontObj(v.ko), koPct, flow: fontObj(v.flow) }
  }
  // CSS 글꼴 이름: 따옴표로 감싸고 안의 따옴표·역슬래시는 막는다
  const q = (name) => `"${String(name).replace(/["\\]/g, '\\$&')}"`
  const SYS = '-apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", "Noto Sans KR", sans-serif'
  const enCss = (l) => (l.en ? `${q(l.en.family)}, ui-monospace, Menlo` : 'ui-monospace, "SF Mono", SFMono-Regular, Menlo')
  // 한글 맞춤 글꼴: 고른 한글 글꼴·크기마다 이름이 달라야 xterm 이 글자 폭을 다시 잰다
  const faceName = (l) => { const k = l.ko || KO_DEFAULT; let x = 0; for (const c of `${k.family}|${k.ps}|${k.bold}|${l.koPct}`) x = (x * 31 + c.charCodeAt(0)) >>> 0; return `HFKo-${x.toString(36)}` }
  function faceCss(l) {
    const k = l.ko || KO_DEFAULT
    const range = 'unicode-range: U+1100-11FF, U+3130-318F, U+A960-A97F, U+AC00-D7AF, U+D7B0-D7FF;'
    const src = (ps) => [ps ? `local(${q(ps)})` : null, `local(${q(k.family)})`].filter(Boolean).join(', ')
    return `@font-face { font-family: ${q(faceName(l))}; src: ${src(k.ps)}; font-weight: 400; size-adjust: ${l.koPct}%; ${range} }\n`
      + `@font-face { font-family: ${q(faceName(l))}; src: ${src(k.bold || k.ps)}; font-weight: 700; size-adjust: ${l.koPct}%; ${range} }`
  }
  // 한글 맞춤 글꼴을 맨 앞에: 한글 범위(unicode-range)만 맡아 다른 글자는 뒤의 고정폭 글꼴로 간다.
  // 뒤에 두면 WebKit(Mac 앱 창·Safari)은 ui-monospace(SF Mono)의 대체 글꼴로 한글을 그려 크기 맞춤이 빠지고 한글 사이가 벌어진다
  const termFont = (l) => `${q(faceName(l))}, ${enCss(l)}, monospace`
  // 대화창처럼 흐르는 줄의 글꼴: 고른 글꼴, 한글은 고른 한글 글꼴 (크기를 키우지 않은 것), 없으면 대화 보기와 같은 시스템 글꼴
  const flowCss = (l) => [l.flow ? q(l.flow.family) : null, l.ko ? q(l.ko.family) : null, SYS].filter(Boolean).join(', ')
  // 글꼴 정의를 바꾸고 고른 글꼴을 먼저 불러 둔다: xterm 은 글자 폭을 처음 잴 때 기억해 두고 글꼴이 늦게 와도 다시 재지 않는다
  let faceReady = Promise.resolve()
  function applyFace(l) {
    let el = document.getElementById('hf-term-face')
    if (!el) { el = document.createElement('style'); el.id = 'hf-term-face'; document.head.append(el) }
    el.textContent = faceCss(l)
    document.body.style.setProperty('--hf-flow', flowCss(l))
    document.body.classList.toggle('tlight', l.light)
    const want = [`400 15px ${q(faceName(l))}`, `700 15px ${q(faceName(l))}`].map((f) => [f, '가'])
    if (l.en) want.push([`15px ${q(l.en.family)}`, 'W'])
    if (l.flow) want.push([`15px ${q(l.flow.family)}`, 'Wa가'])
    faceReady = document.fonts?.load ? Promise.all(want.map(([f, t]) => document.fonts.load(f, t))).then(() => {}, () => {}) : Promise.resolve()
    return faceReady
  }
  applyFace(termLook())
  const lookOpts = (l) => ({ fontFamily: termFont(l), fontSize: l.size, lineHeight: l.gap, theme: l.light ? LIGHT : DARK, minimumContrastRatio: l.light ? 4.5 : 1 })
  function setLook(next) {
    const l = { ...termLook(), ...next }
    try { localStorage.setItem('hfterm', JSON.stringify(l)) } catch { /* 이번 창에만 */ }
    applyFace(l).then(() => {
      for (const t of terms) t.restyle(l)
      for (const c of ctls) { if (c.el.isConnected) c.sync(); else ctls.delete(c) }
      renderTermLook()
    })
  }

  // 이 Mac 에 깔린 글꼴 (서버가 NSFontManager 로 읽음): [{ family, ps, bold, mono, ko }]
  let fontList = null
  let fontReq = null
  let fontNote = ''
  function loadFonts(fresh) {
    if (fontList && !fresh) return Promise.resolve(fontList)
    if (fontReq) return fontReq
    fontReq = HF.api(`/api/fonts${fresh ? '?fresh=1' : ''}`, null, { timeout: 30000 })
      .then((r) => { fontList = r.fonts || []; fontNote = r.note || ''; return fontList })
      .catch((e) => { fontNote = e.message; return fontList || [] })
      .finally(() => { fontReq = null })
    return fontReq
  }
  // 글꼴 고르기 칸 (드롭다운 하나). 고정폭 글꼴을 고르면 터미널처럼 칸을 맞추고, 일반 글꼴을 고르면 입력창 위의 글이 대화창처럼 흐른다.
  // 대화창처럼일 때도 입력창·메뉴·표 같은 칸 맞춤 줄은 고정폭 글꼴(마지막에 고른 고정폭, 없으면 SF Mono)로
  const SYS_FONT = '__system__'
  function mainFontSelect(l, attrs = {}) {
    const { h } = HF
    const list = fontList || []
    const cur = l.font === 'chat' ? (l.flow?.family || SYS_FONT) : (l.en?.family || '')
    const known = !cur || cur === SYS_FONT || list.some((f) => f.family === cur)
    const opt = (f) => h('option', { value: f.family, selected: cur === f.family || null }, f.family)
    return h('select', { ...attrs, onchange: (e) => {
      const fam = e.target.value
      if (!fam) return setLook({ font: 'mono', en: null })
      if (fam === SYS_FONT) return setLook({ font: 'chat', flow: null })
      const f = list.find((x) => x.family === fam)
      const pick = { family: fam, ps: f?.ps || null, bold: f?.bold || null }
      setLook(f && !f.mono ? { font: 'chat', flow: pick } : { font: 'mono', en: pick })
    } },
      h('option', { value: '', selected: cur === '' || null }, 'SF Mono (기본)'),
      h('option', { value: SYS_FONT, selected: cur === SYS_FONT || null }, '시스템 글꼴 (대화 보기와 같음)'),
      known ? null : h('option', { value: cur, selected: true }, cur),
      [['고정폭 글꼴 · 칸 맞춤', list.filter((f) => f.mono)], ['일반 글꼴 · 대화창처럼 흘러요', list.filter((f) => !f.mono)]]
        .filter(([, fs]) => fs.length).map(([label, fs]) => h('optgroup', { label }, fs.map(opt))))
  }
  // 한글 글꼴 고르기 (한글이 든 글꼴만)
  function koFontSelect(l, attrs = {}) {
    const { h } = HF
    const list = (fontList || []).filter((f) => f.ko && f.family !== KO_DEFAULT.family)
    const cur = l.ko?.family || ''
    return h('select', { ...attrs, onchange: (e) => {
      const fam = e.target.value
      const f = list.find((x) => x.family === fam)
      setLook({ ko: fam ? { family: fam, ps: f?.ps || null, bold: f?.bold || null } : null })
    } },
      h('option', { value: '', selected: !cur || null }, `${KO_DEFAULT.family} (기본)`),
      cur && !list.some((f) => f.family === cur) ? h('option', { value: cur, selected: true }, cur) : null,
      list.map((f) => h('option', { value: f.family, selected: cur === f.family || null }, f.family)))
  }

  // 칸을 그대로 둘 줄: 선·상자·블록 글자(표, 로고, 구분선), 입력창 위의 고르기 목록("/명령  설명", "+ 파일"), 줄 번호가 붙은 코드
  const KEEP_GRID = /[\u2500-\u259F]|^\s{2,}(\/[\w:.-]|\+ \S)|^\s*\d+\s{1,2}[+-]?\s/
  // 대화창처럼 풀 줄: 입력창 위의 줄 중 칸을 그대로 둘 줄을 뺀 것. 입력창을 못 찾으면 없음
  function freeLines(T) {
    let top = inputTop(T)
    if (top == null) return []
    const b = T.buffer.active
    const line = (i) => b.getLine(b.viewportY + i)?.translateToString(true) || ''
    // 입력창 바로 위의 고르기 목록: 아래에서부터 "/명령"·"+ 파일" 줄(고른 줄 ❯ 포함)과 그 사이 깊게 들여 쓴 설명 줄
    let k = top
    for (let i = top - 1; i >= 0 && i >= top - 16; i--) {
      const l = line(i)
      if (/^\s*[❯›]?\s*(\/[\w:.-]|\+ \S)/.test(l)) k = i
      else if (k < top && /^\s{6,}\S/.test(l)) continue
      else break
    }
    top = k
    const out = []
    for (let i = 0; i < top; i++) {
      const l = line(i)
      if (l.trim() && !KEEP_GRID.test(l)) out.push(i)
    }
    return out
  }
  // 입력창이 시작하는 줄 (아래쪽의 마지막 두 선 중 위, 메뉴 창의 윗선 ▔ 도 선으로 친다). 못 찾으면 null
  function inputTop(T) {
    const b = T.buffer.active
    const rules = []
    for (let i = Math.floor(T.rows * 0.4); i < T.rows; i++) {
      const l = b.getLine(b.viewportY + i)?.translateToString(true) || ''
      if (/^\s?[─━▔]/.test(l) && (l.match(/[─━▔]/g)?.length || 0) >= Math.min(40, T.cols / 2)) rules.push(i)
    }
    const last = rules[rules.length - 1]
    const prev = rules[rules.length - 2]
    if (last == null) return null
    return prev != null && last - prev <= 20 ? prev : last
  }
  // 세션 화면 위쪽의 글자 고르기: 글꼴(드롭다운 하나), 크기
  const ctls = new Set()
  function lookCtl() {
    const { h } = HF
    const fontBox = h('span', { class: 'tlfont' })
    const minus = h('button', { type: 'button', 'aria-label': '터미널 글자 작게', onclick: () => setLook({ size: termLook().size - 1 }) }, '−')
    const plus = h('button', { type: 'button', 'aria-label': '터미널 글자 크게', onclick: () => setLook({ size: termLook().size + 1 }) }, '+')
    const num = h('span', { class: 'tlnum' })
    const el = h('div', { class: 'tlctl', role: 'group', 'aria-label': '터미널 글자' }, fontBox,
      h('div', { class: 'tlseg', role: 'group', 'aria-label': '터미널 글자 크기' }, minus, num, plus))
    const sync = () => {
      const l = termLook()
      fontBox.replaceChildren(mainFontSelect(l, { class: 'tlsel', 'aria-label': '터미널 글꼴', title: '고정폭 글꼴은 칸을 맞추고, 일반 글꼴은 대화창처럼 흘러요 (한글 글꼴·크기는 설정 → 터미널 글자)' }))
      num.textContent = `${l.size}`
      minus.disabled = l.size <= 11
      plus.disabled = l.size >= 22
    }
    sync()
    ctls.add({ el, sync })
    if (!fontList) loadFonts().then(() => { if (el.isConnected) sync() })
    return el
  }

  // 그리는 방식과 대화창처럼 풀 줄 (앱 터미널과 밖의 터미널 세션의 대화 화면이 같이 쓴다).
  // 고정폭은 GPU(WebGL) 로 그려 가볍게 (Ghostty·VS Code 터미널처럼). 일반 글꼴(대화창처럼)은 줄마다 CSS 를 써야 해서
  // 글자를 웹 페이지 요소로 그리는 방식(DOM)으로. WebGL 이 없거나 그래픽이 끊기면(context loss) DOM 으로 돌아간다.
  // 풀 줄(rowsToFree)에는 hf-free 를 붙인다: xterm 이 줄을 그린 바로 그때(같은 화면 갱신 안에서) 고르므로 스크롤로 줄이 밀려도 엉뚱한 줄에 씌워지지 않는다
  function renderKit(me, T, inner, rowsToFree) {
    me.gl = null
    const gpu = (on) => {
      if (!on || !window.WebglAddon) {
        if (me.gl) { try { me.gl.dispose() } catch { /* 이미 */ } me.gl = null }
        return
      }
      if (me.gl) return
      try {
        const gl = new window.WebglAddon.WebglAddon()
        gl.onContextLoss(() => { try { gl.dispose() } catch { /* 이미 */ } if (me.gl === gl) me.gl = null })
        T.loadAddon(gl)
        me.gl = gl
      } catch { me.gl = null }
    }
    let freeOn = false
    const free = () => {
      const els = inner.querySelector('.xterm-rows')?.children
      if (!els) return
      if (termLook().font !== 'chat' || me.gl || me.gone) {
        if (freeOn) { for (const el of els) el.classList.remove('hf-free'); freeOn = false }
        return
      }
      const rows = new Set(rowsToFree(T))
      for (let i = 0; i < els.length; i++) els[i].classList.toggle('hf-free', rows.has(i))
      freeOn = true
    }
    T.onRender(free)
    return { gpu, free }
  }

  // ── 앱 안 네이티브 터미널 (Mac 앱): Ghostty 엔진의 터미널 뷰를 이 자리에 겹쳐 띄운다 ──
  // 앱(Tauri)이 있으면 xterm 대신 자리만 두고 그 위치·크기를 앱에 알린다. 그리기·키·크기는 앱이 맡고 서버로 바로 보낸다 (웹소켓 없음).
  // 네이티브 뷰는 웹 화면 위에 그려지므로, 대화창·메뉴가 열리면 이 창의 네이티브 터미널을 잠깐 숨긴다.
  // 앱이 없거나(브라우저) 네이티브로 못 띄우면 웹 터미널(xterm)로
  const tauriInvoke = window.__TAURI__?.core?.invoke
  // 설정에서 웹으로 바꿨으면 네이티브를 쓰지 않는다 (이 창에 기억)
  const nativeWanted = () => { try { return localStorage.getItem('hfdraw') !== 'web' } catch { return true } }
  let NATIVE = tauriInvoke ? null : false
  const nativeOp = (args) => tauriInvoke('native_term', { args })
  if (tauriInvoke) nativeOp({ op: 'ok' }).then(() => { NATIVE = true }, () => { NATIVE = false })
  const nativeConfig = (l) => {
    const t = l.light ? LIGHT : DARK
    // 고른 글꼴이 없으면 시스템 고정폭 글꼴(이름으로는 안 깔린 SF Mono) → SF Mono → Menlo 순서로 찾고, 한글은 그 뒤에서
    const picked = l.font === 'mono' ? l.en?.family : l.flow?.family
    const fonts = [...(picked ? [picked] : ['.AppleSystemUIFontMonospaced', 'SF Mono']), 'Menlo', (l.ko || KO_DEFAULT).family]
    return JSON.stringify({ fonts, size: l.size, light: l.light, bg: t.background, fg: t.foreground, cellHeight: Math.round((l.gap - 1.15) * 60) })
  }
  let nativeHidden = false
  // force: 새로 붙인 터미널에도 지금 상태를 맞춘다 (답 창·대화창이 이미 열린 채 화면이 새로 그려져 터미널이 새로 붙으면
  // 그 터미널만 위에 떠 답 창을 가렸다)
  const syncOverlay = (force = false) => {
    if (!NATIVE) return
    const open = !!document.querySelector('dialog[open], .ctxmenu')
    if (open === nativeHidden && force !== true) return
    nativeHidden = open
    nativeOp({ op: open ? 'hide' : 'show' }).catch(() => {})
  }
  if (tauriInvoke) new MutationObserver(syncOverlay).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ['open'] })

  function mkNativeTerm(id, { focus = false } = {}) {
    const { h } = HF
    const box = h('div', { class: 'sterm snative' })
    const me = { id, box, gone: false, attached: false, last: '', web: null, timer: null, ro: null }
    terms.add(me)
    // 웹 화면에서의 자리 (안 보이면 화면 밖으로: 다시 만들지 않고 치워 둔다)
    const rectOf = () => {
      const r = box.getBoundingClientRect()
      const shown = box.isConnected && box.offsetParent !== null && r.width > 2 && r.height > 2
      return shown ? { x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height) } : { x: -20000, y: -20000, w: 10, h: 10 }
    }
    const place = () => {
      if (me.gone || !me.attached) return
      const r = rectOf()
      const k = `${r.x},${r.y},${r.w},${r.h}`
      if (k === me.last) return
      me.last = k
      nativeOp({ op: 'rect', id, ...r }).catch(() => {})
    }
    // 네이티브로 못 띄우면 웹 터미널로 바꿔 끼운다
    const fallback = () => {
      NATIVE = false
      const web = mkTerm(id, { focus, web: true })
      box.className = web.box.className
      box.replaceChildren(...web.box.childNodes)
      web.box = box
      me.web = web
    }
    me.restyle = (l) => (me.web ? me.web.restyle?.(l) : nativeOp({ op: 'config', config: nativeConfig(l) }).catch(() => {}))
    me.focus = () => (me.web ? me.web.focus() : nativeOp({ op: 'focus', id }).catch(() => {}))
    me.dispose = () => {
      terms.delete(me)
      me.gone = true
      clearInterval(me.timer)
      try { me.ro?.disconnect() } catch { /* 이미 */ }
      window.removeEventListener('resize', place)
      if (me.web) { me.web.dispose(); return }
      if (me.attached) nativeOp({ op: 'detach', id }).catch(() => {})
    }
    requestAnimationFrame(async () => {
      if (me.gone) return
      try {
        await nativeOp({ op: 'attach', id, config: nativeConfig(termLook()), ...rectOf() })
      } catch {
        if (!me.gone) fallback()
        return
      }
      NATIVE = true
      if (me.gone) { nativeOp({ op: 'detach', id }).catch(() => {}); return }
      me.attached = true
      me.last = ''
      place()
      me.ro = new ResizeObserver(place)
      me.ro.observe(box)
      window.addEventListener('resize', place)
      // 크기는 그대로인데 자리만 바뀌는 것(옆 칸 열고 닫기 등)은 크기 관찰로 못 잡아 자주 본다
      me.timer = setInterval(place, 250)
      syncOverlay(true)
      if (focus && !nativeHidden) me.focus()
    })
    return me
  }

  // 터미널 안 주소: ⌘(또는 Ctrl)+클릭하면 기본 브라우저로 연다. 줄이 접혀 이어진 긴 주소도 한 주소로 본다.
  // 앱에서는 바깥 주소 창 열기가 기본 브라우저로 간다. http·https 만
  const LINK_RE = /\b(?:https?:\/\/|www\.)[^\s"'<>`{}|\\^─-╿　-〿＀-￯]+/g
  function openLink(e, uri) {
    if (!(e?.metaKey || e?.ctrlKey)) return
    let u
    try { u = new URL(/^www\./i.test(uri) ? `https://${uri}` : uri) } catch { return }
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return
    window.open(u.href, '_blank', 'noopener')
  }
  function linkify(T) {
    // OSC 8 링크 (프로그램이 글자에 주소를 단 것)
    T.options.linkHandler = { activate: (e, uri) => openLink(e, uri), allowNonHttpProtocols: false }
    T.registerLinkProvider({
      provideLinks(y, done) {
        const buf = T.buffer.active
        // 접혀 이어진 줄을 한 줄로: 위로는 이 줄이 이어진 줄인 동안, 아래로는 다음 줄이 이어진 줄인 동안
        let top = y - 1
        while (top > 0 && buf.getLine(top)?.isWrapped) top--
        let bot = y - 1
        while (buf.getLine(bot + 1)?.isWrapped) bot++
        if (bot - top > 20) return done(undefined)
        let text = ''
        const at = [] // 글자(UTF-16 한 단위)마다 [줄, 칸] (넓은 글자의 뒤 칸은 건너뜀)
        for (let r = top; r <= bot; r++) {
          const line = buf.getLine(r)
          if (!line) break
          for (let x = 0; x < line.length; x++) {
            const c = line.getCell(x)
            if (!c || c.getWidth() === 0) continue
            const ch = c.getChars() || ' '
            for (let k = 0; k < ch.length; k++) at.push([r, x])
            text += ch
          }
        }
        const links = []
        for (const m of text.matchAll(LINK_RE)) {
          let url = m[0].replace(/[.,;:!?]+$/, '')
          if (url.endsWith(')') && !url.includes('(')) url = url.slice(0, -1)
          if (url.length < 8) continue
          const a = at[m.index], b = at[m.index + url.length - 1]
          if (!a || !b || b[0] < y - 1 || a[0] > y - 1) continue
          links.push({ text: url, range: { start: { x: a[1] + 1, y: a[0] + 1 }, end: { x: b[1] + 1, y: b[0] + 1 } }, decorations: { underline: true, pointerCursor: true }, activate: (e) => openLink(e, url) })
        }
        done(links.length ? links : undefined)
      },
    })
  }

  // 다른 기기를 보는 중: 그 기기의 터미널 (이 앱 서버가 터널로 이어 줌). 보기만 할 때는 그 기기 크기 그대로 이 칸에 다 들어가게 글자를 줄이고,
  // 눌러서 입력하면 설정의 글꼴·크기로 이 칸에 맞춰 그 크기를 그 기기 터미널에 알린다 (입력하는 쪽이 크기를 갖는다. 그 Mac 에서 다시 치면 그쪽으로)
  function mkPeerTerm(id) {
    const { h } = HF
    const inner = h('div', { class: 'stermx speerx' })
    const note = h('p', { class: 'stermnote', hidden: true })
    // 위 띠(지금 보는 기기 · [그 Mac 창 열기])가 있으니 터미널에는 따로 문구를 달지 않는다
    const box = h('div', { class: 'sterm speer' }, inner, note)
    if (!window.Terminal) { note.hidden = false; note.textContent = '터미널 화면을 불러오지 못했어요'; return { id, box, dispose() {}, focus() {} } }
    const T = new window.Terminal({ ...lookOpts(termLook()), cursorBlink: true, scrollback: 5000, cols: 100, rows: 30, macOptionIsMeta: true })
    const fit = window.FitAddon ? new window.FitAddon.FitAddon() : null
    if (fit) T.loadAddon(fit)
    linkify(T)
    // owner: 이쪽이 크기를 가졌나 (눌러서 입력하면). pty: 그 기기 터미널의 지금 크기
    const me = { id, box, T, ws: null, gone: false, dead: false, timer: null, ro: null, muted: false, owner: false, pty: null }
    const send = (o) => { if (me.ws?.readyState === 1) me.ws.send(JSON.stringify(o)) }
    // 이쪽 칸에 설정의 글꼴·크기로 맞추고 그 크기를 그 기기에
    const claim = () => {
      if (!fit) return
      me.owner = true
      Object.assign(T.options, lookOpts(termLook()))
      requestAnimationFrame(() => {
        try { if (inner.clientWidth > 0 && inner.clientHeight > 0) fit.fit() } catch { /* 숨겨진 동안 */ }
        if (!me.pty || me.pty.c !== T.cols || me.pty.r !== T.rows) send({ t: 'r', c: T.cols, r: T.rows })
      })
    }
    // 친 키를 그 기기로. 지난 출력을 다시 트는 동안(muted)에는 xterm 이 터미널 질문에 스스로 하는 답을 보내지 않는다
    const keyIn = (d) => {
      if (me.muted) return
      if (!me.owner) claim()
      send({ t: 'i', d })
    }
    T.onData(keyIn)
    // 앱(WebKit) 의 한글 입력: 조합 중인 글자를 모았다가 완성된 글자로 보낸다 (이것 없이는 자모가 따로 가 "ㅇㅁㄹ" 처럼 들어갔다)
    termKeys(me, inner, keyIn)
    // 보기만 할 때: 그 기기 터미널 크기(칸 수)는 그대로 두고, 이 칸에 다 들어가게 글자 크기만 줄인다 (넘치면 위쪽 줄이 가려졌다)
    let baseSize = T.options.fontSize
    const fitFont = () => {
      if (me.owner) return
      const sc = T.element?.querySelector('.xterm-screen')
      if (!sc || !inner.clientWidth || !inner.clientHeight || !sc.offsetWidth || !sc.offsetHeight) return
      const k = Math.min(inner.clientWidth / sc.offsetWidth, inner.clientHeight / sc.offsetHeight)
      const fs = Math.max(8, Math.min(baseSize, Math.floor(T.options.fontSize * k * 2) / 2))
      if (Math.abs(fs - T.options.fontSize) >= 0.5) { T.options.fontSize = fs; requestAnimationFrame(fitFont) }
    }
    me.dispose = () => {
      me.gone = true
      terms.delete(me)
      try { me.ro?.disconnect() } catch { /* 이미 */ }
      clearTimeout(me.timer)
      try { me.ws?.close() } catch { /* 이미 */ }
      try { T.dispose() } catch { /* 이미 */ }
    }
    me.focus = () => { try { T.focus() } catch { /* 아직 안 열림 */ } }
    // 설정 → 터미널 글자를 바꾸면 따라간다
    me.restyle = (l) => {
      Object.assign(T.options, lookOpts(l))
      baseSize = T.options.fontSize
      if (me.owner) claim(); else requestAnimationFrame(fitFont)
    }
    terms.add(me)
    const connect = () => {
      const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/peer/${encodeURIComponent(HF.device)}/term/ws?id=${encodeURIComponent(id)}`)
      ws.binaryType = 'arraybuffer'
      me.ws = ws
      ws.onopen = () => { note.hidden = true }
      ws.onmessage = (e) => {
        if (typeof e.data !== 'string') { T.write(new Uint8Array(e.data)); return }
        let m = {}
        try { m = JSON.parse(e.data) } catch { return }
        if (m.t === 'size' && m.c > 0 && m.r > 0) {
          me.pty = { c: m.c, r: m.r }
          // 그 Mac(또는 다른 창)에서 입력해 크기를 가져갔으면 보기만으로 돌아가 그 크기로
          if (me.owner && (m.c !== T.cols || m.r !== T.rows)) me.owner = false
          if (!me.owner) { try { T.resize(m.c, m.r); requestAnimationFrame(fitFont) } catch { /* 열기 전 */ } }
        }
        if (m.t === 'replay') { me.muted = true; T.reset() }
        if (m.t === 'live') T.write('', () => { me.muted = false })
        if (m.t === 'exit') { me.dead = true; note.hidden = false; note.textContent = `그 Mac 의 이 터미널은 끝났어요${m.code != null ? ` (코드 ${m.code})` : ''}.` }
        if (m.t === 'gone') { note.hidden = false; note.textContent = '그 Mac 의 이 터미널에 닿지 않아요. 다시 잇는 중이에요…' }
      }
      ws.onclose = () => {
        if (me.gone || me.dead) return
        note.hidden = false
        if (!note.textContent) note.textContent = '그 Mac 과 연결이 끊겼어요. 다시 잇는 중이에요…'
        me.timer = setTimeout(connect, 2000)
      }
    }
    faceReady.then(() => requestAnimationFrame(() => {
      if (me.gone) return
      T.open(inner)
      me.ro = new ResizeObserver(() => { if (me.owner) claim(); else { T.options.fontSize = baseSize; requestAnimationFrame(fitFont) } })
      me.ro.observe(inner)
      // 눌러서 초점이 오면 이쪽이 크기를 갖는다
      T.textarea?.addEventListener('focus', () => { if (!me.muted) claim() })
      connect()
    }))
    return me
  }

  function mkTerm(id, { focus = false, web = false } = {}) {
    // 다른 기기를 보는 중: 그 기기의 터미널은 이 앱 것이 아니라 붙이지 않는다 (그 Mac 창에서 열기)
    if (HF.device) return mkPeerTerm(id)
    if (!web && NATIVE !== false && nativeWanted()) return mkNativeTerm(id, { focus })
    const { h } = HF
    const inner = h('div', { class: 'stermx' })
    const note = h('p', { class: 'stermnote', hidden: true })
    const box = h('div', { class: 'sterm' }, inner, note)
    if (!window.Terminal || !window.FitAddon) { note.hidden = false; note.textContent = '터미널 화면을 불러오지 못했어요'; return { id, box, dispose() {}, focus() {} } }
    const T = new window.Terminal({ ...lookOpts(termLook()), cursorBlink: true, scrollback: 5000, macOptionIsMeta: true })
    const fit = new window.FitAddon.FitAddon()
    T.loadAddon(fit)
    linkify(T)
    // muted: 지난 출력을 다시 트는 동안. 그 안의 터미널 질문(기기 정보, 커서 위치 등)에 xterm 이 또 답하면
    // 프로그램이 Esc 키 등으로 받아 버리므로, 그동안 나오는 답은 보내지 않는다
    const me = { id, box, T, fit, ws: null, ro: null, dead: false, gone: false, timer: null, muted: false }
    terms.add(me)
    const { gpu, free } = renderKit(me, T, inner, freeLines)
    // 글자 모양 바꾸기: 칸 크기가 바뀌므로 다시 맞춰 가상 터미널 크기도 바꾼다 (프로그램이 다시 그림)
    me.restyle = (l) => { gpu(l.font === 'mono'); Object.assign(T.options, lookOpts(l)); refit(); free() }
    me.dispose = () => {
      terms.delete(me)
      me.gone = true
      me.dead = true
      clearTimeout(me.timer)
      try { me.ro?.disconnect() } catch { /* 이미 */ }
      try { me.ws?.close() } catch { /* 이미 */ }
      try { me.T?.dispose() } catch { /* 이미 */ }
    }
    me.focus = () => { try { T.focus() } catch { /* 아직 안 열림 */ } }
    const send = (o) => { if (me.ws?.readyState === 1) me.ws.send(JSON.stringify(o)) }
    // 사람이 친 키: 지난 출력을 다시 트는 중(muted)이거나 연결이 끊긴 동안에는 모아 두었다가 이어지면 보낸다.
    // xterm 이 터미널 질문에 스스로 하는 답(기기 정보 ESC[?…c, 커서 위치 ESC[…R 등)은 다시 트는 동안 버린다.
    // 10초 넘게 묵은 키는 버린다 (한참 뒤에 엉뚱한 화면에 들어가지 않게)
    const REPLY = /^\x1b(\[[?>=]?[\d;]*[cRnt]|\[\?[\d;]*\$y|\][\d;]*[^\x07\x1b]*(\x07|\x1b\\)|P[\s\S]*\x1b\\)$/
    const held = []
    const flush = () => {
      if (me.muted || me.ws?.readyState !== 1) return
      const now = Date.now()
      const d = held.splice(0).filter((x) => now - x.at < 10000).map((x) => x.d).join('')
      if (d) send({ t: 'i', d })
    }
    const input = (d, auto) => {
      // 입력하는 쪽이 크기를 갖는다: 다른 화면(다른 창·다른 Mac)이 크기를 가져갔으면 이 칸 크기로 되찾는다
      if (!auto && me.pty && (me.pty.c !== T.cols || me.pty.r !== T.rows)) send({ t: 'r', c: T.cols, r: T.rows })
      if (!me.muted && me.ws?.readyState === 1) { flush(); send({ t: 'i', d }); return }
      if (auto && me.muted && REPLY.test(d)) return
      if (held.reduce((n, x) => n + x.d.length, 0) < 4096) held.push({ d, at: Date.now() })
    }
    T.onData((d) => input(d, true))
    T.onResize(({ cols, rows }) => send({ t: 'r', c: cols, r: rows }))
    termKeys(me, inner, (d) => input(d, false))
    const refit = () => { try { if (inner.clientWidth > 0 && inner.clientHeight > 0) fit.fit() } catch { /* 숨겨진 동안 */ } }
    const connect = () => {
      const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/term/ws?id=${encodeURIComponent(id)}`)
      ws.binaryType = 'arraybuffer'
      me.ws = ws
      ws.onopen = () => { note.hidden = true; refit(); send({ t: 'r', c: T.cols, r: T.rows }); flush() }
      ws.onmessage = (e) => {
        if (typeof e.data !== 'string') { T.write(new Uint8Array(e.data)); return }
        let m = {}
        try { m = JSON.parse(e.data) } catch { return }
        if (m.t === 'size') me.pty = { c: m.c, r: m.r }
        if (m.t === 'replay') { me.muted = true; T.reset() }
        // 앞서 넣은 지난 출력을 xterm 이 다 처리한 뒤에 답을 다시 보낸다
        if (m.t === 'live') T.write('', () => { me.muted = false; flush() })
        if (m.t === 'exit') { me.dead = true; note.hidden = false; note.textContent = `Claude Code 가 끝났어요${m.code != null ? ` (코드 ${m.code})` : ''}. 대화는 남아 있어 [터미널로 이어 열기]로 다시 열 수 있어요.` }
        if (m.t === 'gone') { me.dead = true; note.hidden = false; note.textContent = '이 터미널은 이제 없어요 (앱을 다시 켰거나 닫은 터미널).' }
      }
      ws.onclose = () => {
        if (me.dead) return
        // 끊긴 동안 친 키는 모아 두었다가 다시 이어지면 보낸다
        note.hidden = false
        note.textContent = '터미널 연결이 끊겼어요. 다시 잇는 중이에요 (그동안 친 키는 이어지면 보내요).'
        me.timer = setTimeout(connect, 1500)
      }
    }
    faceReady.then(() => requestAnimationFrame(() => {
      if (me.gone) return
      T.open(inner)
      gpu(termLook().font === 'mono')
      refit()
      // 같은 터미널을 여러 창에서 볼 때: 누른(초점이 간) 창의 크기로 맞춘다
      T.textarea?.addEventListener('focus', () => { refit(); send({ t: 'r', c: T.cols, r: T.rows }) })
      me.ro = new ResizeObserver(refit)
      me.ro.observe(inner)
      connect()
      if (focus) T.focus()
    }))
    return me
  }

  // ── 밖의 터미널 세션의 대화: 앱 터미널과 같은 터미널 화면(xterm)에 Claude Code 화면처럼 그린다 ──
  // 그 터미널 화면 자체는 밖의 앱(Ghostty·Terminal)이 들고 있어 그대로 옮겨 올 수 없으니, 대화 기록을 Claude Code 처럼 다시 그린다:
  // ❯ 내 말(띠) · ⏺ 답(굵게·코드 색) · ⏺ 도구(인자) ⎿ 결과(앞 3줄). 글꼴·크기·색은 설정 → 터미널 글자를 따른다. 말은 아래 입력창으로(메시지)
  const CSI = '\x1b['
  // 글자 폭: 한글·한자·전각·이모지는 두 칸
  const wideCp = (cp) => (cp >= 0x1100 && cp <= 0x115f) || (cp >= 0x2e80 && cp <= 0xa4cf && cp !== 0x303f) || (cp >= 0xac00 && cp <= 0xd7a3)
    || (cp >= 0xf900 && cp <= 0xfaff) || (cp >= 0xfe30 && cp <= 0xfe4f) || (cp >= 0xff00 && cp <= 0xff60) || (cp >= 0xffe0 && cp <= 0xffe6)
    || (cp >= 0x1f300 && cp <= 0x1faff) || (cp >= 0x20000 && cp <= 0x3fffd)
  const ANSI = /\x1b\[[0-9;]*[A-Za-z]/g
  const visWidth = (t) => { let w = 0; for (const ch of t.replace(ANSI, '')) w += wideCp(ch.codePointAt(0)) ? 2 : 1; return w }
  // 보이는 폭 n 칸까지 (넘으면 … 로)
  function cutW(t, n) {
    let w = 0
    let out = ''
    for (const ch of String(t)) {
      const cw = wideCp(ch.codePointAt(0)) ? 2 : 1
      if (w + cw > n - 1) return `${out}…`
      out += ch
      w += cw
    }
    return out
  }
  // ANSI 가 섞인 한 줄을 width 칸에 맞춰 나눈다 (되도록 빈칸에서). 이어지는 줄은 indent 칸 들여 쓴다
  function wrapAnsi(line, width, indent) {
    width = Math.max(indent + 10, width)
    const out = []
    let cur = ''
    let w = 0
    let cut = -1
    for (const t of line.match(/\x1b\[[0-9;]*[A-Za-z]|[\s\S]/gu) || []) {
      if (t.charCodeAt(0) === 27) { cur += t; continue }
      const cw = wideCp(t.codePointAt(0)) ? 2 : 1
      if (w + cw > width) {
        if (cut > 0) {
          const rest = cur.slice(cut + 1)
          out.push(cur.slice(0, cut))
          cur = ' '.repeat(indent) + rest
          w = indent + visWidth(rest)
        } else {
          out.push(cur)
          cur = ' '.repeat(indent)
          w = indent
        }
        cut = -1
      }
      if (t === ' ' && w > indent) cut = cur.length
      cur += t
      w += cw
    }
    out.push(cur)
    return out
  }
  // 마크다운 한 줄 안: `코드` 색, **굵게**, *기울임*, [글](주소)
  function mdInline(t, light) {
    const code = `${CSI}38;5;${light ? 25 : 117}m`
    return t
      .replace(/`([^`]+)`/g, (_, c) => `${code}${c}${CSI}39m`)
      .replace(/\*\*([^*]+)\*\*/g, `${CSI}1m$1${CSI}22m`)
      .replace(/(^|[^*\w])\*([^*\s][^*]*?)\*(?!\w)/g, `$1${CSI}3m$2${CSI}23m`)
      .replace(/\[([^\]]+)\]\((https?:[^)\s]+)\)/g, `${CSI}4m$1${CSI}24m ${CSI}2m($2)${CSI}22m`)
  }
  // 마크다운 글 → 줄들 (제목은 굵게, 코드 묶음은 다른 색, 인용은 │, 구분선은 ─)
  function mdBlock(text, light) {
    const out = []
    let fence = false
    for (const raw of String(text).replace(/\r/g, '').split('\n')) {
      if (/^\s*```/.test(raw)) { fence = !fence; continue }
      if (fence) { out.push(`${CSI}38;5;${light ? 238 : 250}m${raw}${CSI}39m`); continue }
      let m
      if ((m = /^(#{1,6})\s+(.*)$/.exec(raw))) out.push(`${CSI}1m${mdInline(m[2], light)}${CSI}22m`)
      else if (/^\s*(-{3,}|\*{3,}|_{3,})\s*$/.test(raw)) out.push(`${CSI}2m${'─'.repeat(40)}${CSI}22m`)
      else if (/^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)+\|?\s*$/.test(raw)) out.push(`${CSI}2m${raw.replace(/[-:]/g, '─')}${CSI}22m`)
      else if ((m = /^\s*>\s?(.*)$/.exec(raw))) out.push(`${CSI}2m│${CSI}22m ${mdInline(m[1], light)}`)
      else out.push(mdInline(raw, light))
    }
    return out
  }
  // 대화 기록 → 터미널 글 (줄은 \r\n). cols 칸에 맞춰 나눈다
  function logText(d, pend, cols, light) {
    const L = []
    const band = `${CSI}48;5;${light ? 254 : 237}m`
    const dim = (t) => `${CSI}2m${t}${CSI}22m`
    const push = (lines) => { if (L.length) L.push(''); L.push(...lines) }
    const wrapAll = (lines, first, rest) => lines.flatMap((l, i) => wrapAnsi((i === 0 ? first : rest) + l, cols - 1, visWidth(rest)))
    // 내 말: 줄 끝까지 띠 (\x1b[K 로 그 줄 나머지를 띠 색으로)
    const mine = (text, note) => wrapAll(String(text).replace(/\r/g, '').split('\n'), '❯ ', '  ')
      .map((l, i, a) => `${band}${l}${i === a.length - 1 && note ? ` ${dim(note)}` : ''}${CSI}K${CSI}0m`)
    const ev = d.events || []
    for (let i = 0; i < ev.length; i++) {
      const e = ev[i]
      const text = String(e.text ?? '')
      if (e.kind === 'user' || e.kind === 'app' || e.kind === 'command') push(mine(text))
      else if (e.kind === 'text' || e.kind === 'result') push(wrapAll(mdBlock(text, light), '⏺ ', '  '))
      else if (e.kind === 'tool') {
        const sp = text.indexOf(' ')
        let name = sp < 0 ? text : text.slice(0, sp)
        const arg = sp < 0 ? '' : text.slice(sp + 1).replace(/\s+/g, ' ').trim()
        const mcp = /^mcp__(.+?)__(.+)$/.exec(name)
        if (mcp) name = `${mcp[1]} · ${mcp[2]}`
        const lines = [`⏺ ${CSI}1m${name}${CSI}22m${arg ? `(${cutW(arg, Math.max(16, cols - visWidth(name) - 6))})` : ''}`]
        // 바로 뒤에 오는 그 도구의 결과: 앞 3줄과 남은 줄 수
        const r = ev[i + 1]?.kind === 'tool_result' ? ev[++i] : null
        if (r) {
          const rl = String(r.text ?? '').replace(/\r/g, '').replace(/\t/g, '  ').split('\n')
          while (rl.length && !rl[rl.length - 1].trim()) rl.pop()
          const shown = rl.slice(0, 3).map((l, k) => `${k ? '     ' : '  ⎿  '}${cutW(l, cols - 6)}`)
          if (!rl.length) shown.push('  ⎿  (결과 없음)')
          if (rl.length > 3) shown.push(`     … +${rl.length - 3} lines`)
          lines.push(...shown.map((l) => (r.ok === false ? `${CSI}31m${l}${CSI}39m` : dim(l))))
        }
        push(lines)
      } else if (e.kind === 'tool_result') push([dim(`  ⎿  ${cutW(text.replace(/\s+/g, ' '), cols - 6)}`)])
      else if (e.kind === 'cmdout') push(wrapAll(mdBlock(text, light), '  ⎿  ', '     ').map(dim))
      else if (e.kind === 'peer') push(wrapAll(text.split('\n'), `${CSI}33m✉${CSI}39m `, '  '))
      else push(wrapAll(text.split('\n'), '', '').map(dim))
    }
    for (const p of pend || []) push(mine(p.text, p.state === 'failed' ? `(${p.error || '못 보냄'})` : p.state === 'sending' ? '(보내는 중…)' : '(보냄)'))
    if (!L.length) L.push(dim(d.codex_error ? `Codex 대화 기록을 읽지 못했어요: ${d.codex_error}` : '아직 대화가 없어요.'))
    return L.join('\r\n')
  }
  // 대화창처럼(일반 글꼴)이면 칸을 맞춰야 하는 줄(선·블록 글자·줄 번호 코드)만 빼고 다 푼다
  function logFreeLines(T) {
    const b = T.buffer.active
    const out = []
    for (let i = 0; i < T.rows; i++) {
      const l = b.getLine(b.viewportY + i)?.translateToString(true) || ''
      if (l.trim() && !KEEP_GRID.test(l)) out.push(i)
    }
    return out
  }
  function mkLogTerm() {
    const { h } = HF
    const inner = h('div', { class: 'stermx' })
    const box = h('div', { class: 'sterm slog' }, inner)
    if (!window.Terminal || !window.FitAddon) return { box, render() {}, dispose() {}, focus() {} }
    const T = new window.Terminal({ ...lookOpts(termLook()), disableStdin: true, cursorBlink: false, scrollback: 20000 })
    const fit = new window.FitAddon.FitAddon()
    T.loadAddon(fit)
    linkify(T)
    const me = { box, T, gone: false, last: null, text: null, ro: null }
    terms.add(me)
    const { gpu, free } = renderKit(me, T, inner, logFreeLines)
    const refit = () => { try { if (inner.clientWidth > 0 && inner.clientHeight > 0) fit.fit() } catch { /* 숨겨진 동안 */ } }
    // 글이 바뀔 때만 다시 쓴다. 맨 아래를 보고 있었으면 계속 맨 아래, 아니면 읽던 자리(아래에서부터 같은 줄 수)
    const draw = () => {
      if (!me.last || !T.cols || me.gone || !T.element) return
      const text = logText(me.last.d, me.last.pend, T.cols, termLook().light)
      if (text === me.text) return
      me.text = text
      const b = T.buffer.active
      const fromBottom = b.baseY - b.viewportY
      T.reset()
      T.write(`${CSI}?25l${text}`, () => { if (fromBottom <= 1) T.scrollToBottom(); else T.scrollToLine(Math.max(0, T.buffer.active.baseY - fromBottom)) })
    }
    me.render = (d, pend) => { me.last = { d, pend }; draw() }
    T.onResize(() => { me.text = null; draw() })
    // WebKit(Mac 앱 창·Safari)에서는 읽기 전용 대화 터미널을 일반 그리기로 (한글 맞춤 글꼴이 그대로 보이는 것을 확인한 방식)
    const useGpu = (l) => l.font === 'mono' && !wkIme()
    me.restyle = (l) => { gpu(useGpu(l)); Object.assign(T.options, lookOpts(l)); refit(); me.text = null; draw(); free() }
    me.focus = () => {}
    me.dispose = () => {
      terms.delete(me)
      me.gone = true
      try { me.ro?.disconnect() } catch { /* 이미 */ }
      try { T.dispose() } catch { /* 이미 */ }
    }
    faceReady.then(() => requestAnimationFrame(() => {
      if (me.gone) return
      T.open(inner)
      gpu(useGpu(termLook()))
      refit()
      me.ro = new ResizeObserver(refit)
      me.ro.observe(inner)
      draw()
    }))
    return me
  }
  // 한 칸 보기의 대화 기록 터미널 (세션을 바꾸면 새로)
  let ltv = null
  // 네이티브 앱의 대화 터미널 (?feed): 대화 기록을 Claude Code 모양의 글(ANSI)로 만들어 앱에 넘긴다 — 앱이 앱 세션과 같은 Ghostty 터미널에 그린다.
  // 앱이 열 수·밝기를 알려 주면(window.hfFeed) 그 폭으로 다시 만들고, 앱의 입력 줄에서 친 말은 window.hfSay 로 받아 보내기와 같은 길로 보낸다
  const feed = { cols: 100, light: false }
  function mkFeed() {
    const box = HF.h('div', { class: 'sterm slog', hidden: true })
    const me = { box, last: null, text: null, gone: false }
    const post = () => {
      if (!me.last || me.gone) return
      const text = logText(me.last.d, me.last.pend, feed.cols, feed.light)
      if (text === me.text) return
      me.text = text
      try { window.webkit.messageHandlers.hf.postMessage({ screen: text, cols: feed.cols }) } catch { /* 앱 밖 */ }
    }
    me.render = (d, pend) => { me.last = { d, pend }; post() }
    me.post = (force) => { if (force) me.text = null; post() }
    me.restyle = () => {}
    me.focus = () => {}
    me.dispose = () => { me.gone = true }
    return me
  }
  window.hfFeed = (cols, light) => { feed.cols = Math.max(20, cols | 0); feed.light = !!light; ltv?.post?.(true) }
  window.hfSay = (text) => { const c = sst; if (!c.el || !c.sid) return false; c.el.ta.value = String(text || ''); sendSay(c); return true }

  function logView(sid) {
    if (ltv?.sid === sid) return ltv
    logDetach()
    ltv = FEED ? mkFeed() : mkLogTerm()
    ltv.sid = sid
    return ltv
  }
  function logDetach() {
    if (!ltv) return
    ltv.dispose()
    ltv = null
  }

  // ── 터미널 키 입력: Mac 에서 기대하는 키와 Mac 앱 창의 한글 입력 ──
  // Mac 앱 창(WKWebView)과 Safari 는 한글을 조합할 때 조합 신호(compositionstart·end) 대신
  // insertText(첫 자모) → insertReplacementText(조합한 글자로 바꿔 끼움) 를 보낸다. xterm.js 는 바꿔 끼움을 버리고
  // keyCode 229 로 자모를 따로 보내 글자가 빠지거나 겹친다 (xterm.js PR #5704, 아직 합쳐지지 않음).
  // 그래서 조합 중인 글자는 모아 두고 커서 자리에 미리 보여 주다가, 다음 글자나 다른 키를 칠 때 완성된 글자를 보낸다.
  // Chrome 처럼 조합 신호가 오는 곳은 xterm.js 에 그대로 맡긴다 (window.HF_FORCE_WK_IME 는 시험용)
  const HANGUL = /[\u1100-\u11FF\u3130-\u318F\uA960-\uA97F\uAC00-\uD7AF\uD7B0-\uD7FF]/
  const MODKEYS = new Set(['Shift', 'Control', 'Alt', 'AltGraph', 'Meta', 'CapsLock', 'Fn', 'FnLock', 'Hyper', 'Super', 'OS'])
  const wkIme = () => !!window.HF_FORCE_WK_IME || (/AppleWebKit/.test(navigator.userAgent) && !/Chrome|Chromium|Edg|Firefox|CriOS/.test(navigator.userAgent))
  function termKeys(me, inner, send) {
    const T = me.T
    const useWk = wkIme()
    let pending = '' // 조합 중인 한글 (아직 보내지 않음)
    let blocked = false // 마지막 keydown 이 입력기(229)라 xterm 에 넘기지 않았는지
    const view = () => inner.querySelector('.composition-view')
    const show = (t) => {
      const v = view()
      const scr = inner.querySelector('.xterm-screen')
      if (!v || !scr || !T.cols || !T.rows) return
      const cw = scr.clientWidth / T.cols
      const ch = scr.clientHeight / T.rows
      const buf = T.buffer.active
      Object.assign(v.style, {
        left: `${Math.min(buf.cursorX, T.cols - 1) * cw}px`, top: `${buf.cursorY * ch}px`, height: `${ch}px`, lineHeight: `${ch}px`,
        fontFamily: T.options.fontFamily, fontSize: `${T.options.fontSize}px`,
      })
      v.textContent = t
      v.classList.add('active')
    }
    const hide = () => { const v = view(); if (v) { v.textContent = ''; v.classList.remove('active') } }
    const flush = () => { if (!pending) return; const t = pending; pending = ''; hide(); send(t) }
    me.imeFlush = flush
    T.attachCustomKeyEventHandler((e) => {
      const shiftEnter = e.key === 'Enter' && e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey
      // keypress·keyup: 아래에서 대신 보낸 키(Shift+Enter)는 xterm 이 keypress 로 한 번 더 보내지 않게 막는다
      if (e.type !== 'keydown') return !shiftEnter
      if (useWk) {
        // 입력기가 처리하는 키: 글자는 input 으로 받는다 (xterm 이 자모를 따로 보내지 않게)
        if (e.keyCode === 229) { blocked = true; return false }
        // Shift 같은 조합키만 누른 것은 조합을 끝내지 않는다. 쌍자음(ㄲ·ㄸ·ㅃ·ㅆ·ㅉ)·ㅒ·ㅖ 를 치려고 Shift 를 누를 때 보내 버리면
        // 입력기는 그 글자를 아직 조합 중으로 들고 있다가 다음 글자에서 다시 보내 두 번 들어간다 (자꾸 → 자자꾸, 있게 → 이있게)
        if (MODKEYS.has(e.key)) return true
        blocked = false
        flush() // Enter·화살표·지우기 같은 키보다 조합한 글자를 먼저
      }
      const plain = !e.altKey && !e.ctrlKey
      // Shift+Enter: 줄바꿈. Ghostty·kitty 처럼 키 신호(CSI 13;2u)로 보낸다 (Claude Code 는 이걸 줄바꿈으로 받고, Enter 는 보내기)
      if (shiftEnter) { send('\x1b[13;2u'); return false }
      // ⌘← 줄 처음, ⌘→ 줄 끝, ⌘⌫ 줄 지우기 (Mac 터미널에서 흔히 쓰는 키)
      if (e.metaKey && plain && !e.shiftKey) {
        const map = { ArrowLeft: '\x01', ArrowRight: '\x05', Backspace: '\x15' }
        if (map[e.key]) { send(map[e.key]); return false }
      }
      return true
    })
    if (!useWk) return
    inner.addEventListener('input', (e) => {
      const t = e.inputType
      const d = e.data ?? ''
      if (t === 'insertReplacementText') { pending = d; if (d) show(d); else hide(); e.stopImmediatePropagation(); return }
      if (t === 'insertText' && d && HANGUL.test(d)) { flush(); pending = d; show(d); e.stopImmediatePropagation(); return }
      if (t === 'deleteContentBackward' && pending) { pending = ''; hide(); e.stopImmediatePropagation(); return }
      if (t === 'insertText' && d) {
        flush()
        // 입력기 키(229) 다음의 숫자·문장부호는 xterm 이 받지 않으므로 여기서 보낸다
        if (blocked) { send(d); e.stopImmediatePropagation() }
      }
    }, true)
    inner.addEventListener('focusout', flush, true)
  }

  // ── 세션 화면 배치: 한 칸·여러 칸, 크게 보기 ──
  // 한 칸: 대화(말풍선)·터미널 칸 하나. 여러 칸: 칸마다 앱 터미널 화면이나 대화(말풍선+입력창)를 하나씩 붙인다.
  // 앱 터미널 세션은 칸 위 띠의 [터미널|대화]로 바꾸고, 밖의 터미널·끝난 세션·앱 세션은 대화로 보인다.
  // 칸 경계를 끌어 크기를 바꾸고(더블클릭하면 같은 크기, 화살표 키로도), 배치·칸의 세션·크기·크게 보기는 이 브라우저에 기억한다.
  // 목록에서 세션을 누르면 고른 칸(파란 테두리)에 들어가고, 칸에 끌어다 놓거나 칸 위 띠에서 골라도 된다
  // 도구 줄에 이 순서로 보인다 (객체 키로만 두면 '1'·'4' 같은 숫자 키가 앞으로 정렬된다)
  const LAYOUT_LIST = [
    ['1', { label: '한 칸', areas: ['a'] }],
    ['2c', { label: '좌우 두 칸', areas: ['a b'] }],
    ['2r', { label: '위아래 두 칸', areas: ['a', 'b'] }],
    ['3c', { label: '세 칸', areas: ['a b c'] }],
    ['1+2', { label: '큰 칸 하나와 오른쪽 두 칸', areas: ['a b', 'a c'] }],
    ['4', { label: '네 칸', areas: ['a b', 'c d'] }],
  ]
  const LAYOUTS = Object.fromEntries(LAYOUT_LIST)
  const GAP = 8 // 칸 사이 (= 경계 손잡이 두께)
  const readJSON = (k, d) => { try { return JSON.parse(store.get(k, '')) ?? d } catch { return d } }
  // 세션 창(새 창, 주소에 ?solo): 한 칸으로만 보고, 큰 창의 배치·목록 기억은 건드리지 않는다
  // 네이티브 앱 칸 안(?embed)도 한 칸으로만: 새 창·여러 칸 없이, 큰 창의 배치 기억도 건드리지 않는다
  const SOLO = new URLSearchParams(location.search).has('solo') || document.documentElement.classList.contains('embed')
  // 네이티브 앱의 세션 탭 머리줄 (?head): 머리줄·도우미 줄만 그리고 터미널·대화는 그리지 않는다
  const HEAD = document.documentElement.classList.contains('embedhead')
  // 네이티브 앱의 세션 탭 본문 (?body): 머리줄 없이 대화(터미널 모양)·입력창만. 끝난 세션도 터미널 모양으로
  const BODY = document.documentElement.classList.contains('embedbody')
  // 앱의 대화 터미널 (?feed): 대화를 앱 세션과 같은 Ghostty 터미널에 그리도록 글만 넘긴다 (xterm 을 띄우지 않음)
  const FEED = document.documentElement.classList.contains('embedfeed')
  const lay = {
    kind: SOLO ? '1' : LAYOUTS[store.get('slayout', '1')] ? store.get('slayout', '1') : '1',
    panes: readJSON('spanes', []), // 칸마다 세션 id (빈 칸은 null)
    sizes: readJSON('ssizes', {}), // 배치마다 { c: 열 비율, r: 줄 비율 }
    active: 0, // 고른 칸
    zoom: -1, // 잠깐 크게 본 칸
    focus: !SOLO && store.get('sfocus', '0') === '1',
    list: !SOLO && store.get('slist', '1') !== '0',
    els: [], splits: [], built: '', init: false,
  }
  const multi = () => lay.kind !== '1'
  function layInfo(kind = lay.kind) {
    const grid = LAYOUTS[kind].areas.map((r) => r.split(' '))
    return { grid, names: [...new Set(grid.flat())], rows: grid.length, cols: grid[0].length }
  }
  function laySizes(info) {
    const s = lay.sizes[lay.kind] || {}
    const ok = (a, n) => Array.isArray(a) && a.length === n && a.every((v) => v > 0)
    return { c: ok(s.c, info.cols) ? s.c : Array(info.cols).fill(1), r: ok(s.r, info.rows) ? s.r : Array(info.rows).fill(1) }
  }
  const saveLay = () => { if (SOLO) return; store.set('slayout', lay.kind); store.set('spanes', JSON.stringify(lay.panes)); store.set('ssizes', JSON.stringify(lay.sizes)) }
  const sum = (a, i = 0, j = a.length) => a.slice(i, j).reduce((m, v) => m + v, 0)

  // 크게 보기(앱 메뉴·세션 목록을 숨김), 목록 숨기기, 한 칸/여러 칸 자리
  function applyChrome() {
    document.body.classList.toggle('sfocus', lay.focus)
    $('sess').classList.toggle('nolist', !lay.list)
    $('sess-chat').hidden = multi()
    $('sess-grid').hidden = !multi()
  }
  // 사이드바 모양 아이콘: close(숨기기, 왼쪽 화살) · open(보기, 오른쪽 화살)
  function panelIcon(dir) {
    const { s } = HF
    return s('svg', { width: 18, height: 18, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', 'stroke-width': 1.8, 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': 'true' },
      s('rect', { x: 3, y: 4, width: 18, height: 16, rx: 2.5 }), s('path', { d: 'M9 4v16' }), s('path', { d: dir === 'close' ? 'M15.5 9.5 13 12l2.5 2.5' : 'M13 9.5 15.5 12 13 14.5' }))
  }
  function setList(show) {
    lay.list = show
    store.set('slist', show ? '1' : '0')
    applyChrome()
    renderBar()
    // 누른 아이콘이 사라지므로 반대쪽 아이콘으로 옮긴다
    requestAnimationFrame(() => (show ? document.querySelector('#sess-filter .sidetog') : $('sess-list-open'))?.focus())
  }
  function toggleFocus() {
    lay.focus = !lay.focus
    store.set('sfocus', lay.focus ? '1' : '0')
    applyChrome()
    renderBar()
  }
  // ⌘⇧F: 크게 보기 켜고 끄기 (Esc 는 Claude Code 가 쓰므로 쓰지 않는다)
  document.addEventListener('keydown', (e) => {
    if (document.body.dataset.view !== 'sessions' || !e.metaKey || !e.shiftKey || e.altKey || e.ctrlKey || e.key.toLowerCase() !== 'f') return
    e.preventDefault()
    e.stopPropagation()
    toggleFocus()
  }, true)

  function renderBar() {
    const { h, s } = HF
    const icon = (kind) => {
      const { grid, names, rows, cols } = layInfo(kind)
      const W = 20, H = 14
      return s('svg', { width: W + 2, height: H + 2, viewBox: `-1 -1 ${W + 2} ${H + 2}`, 'aria-hidden': 'true' },
        ...names.map((n) => {
          const cells = grid.flatMap((r, i) => r.map((x, j) => (x === n ? [i, j] : null))).filter(Boolean)
          const r0 = Math.min(...cells.map((c) => c[0])), r1 = Math.max(...cells.map((c) => c[0]))
          const c0 = Math.min(...cells.map((c) => c[1])), c1 = Math.max(...cells.map((c) => c[1]))
          const cw = W / cols, rh = H / rows
          return s('rect', { x: c0 * cw + 0.8, y: r0 * rh + 0.8, width: (c1 - c0 + 1) * cw - 1.6, height: (r1 - r0 + 1) * rh - 1.6, rx: 1.5 })
        }))
    }
    HF.fill($('sess-bar'),
      // 목록을 숨겼을 때만: 다시 보이는 아이콘 (목록 위의 숨기기 아이콘과 같은 모양, 방향만 반대)
      lay.focus || lay.list ? null : h('button', { id: 'sess-list-open', class: 'sidetog light', type: 'button', 'aria-label': '세션 목록 보기', title: '세션 목록 보기', 'aria-controls': 'sess-side', onclick: () => setList(true) }, panelIcon('open')),
      h('div', { class: 'lseg', role: 'group', 'aria-label': '칸 배치' },
        LAYOUT_LIST.map(([k, v]) => h('button', { type: 'button', class: k === lay.kind ? 'on' : null, 'aria-pressed': String(k === lay.kind), title: v.label, 'aria-label': v.label, onclick: () => setLayout(k) }, icon(k)))),
      multi() ? h('span', { class: 'sub sbar-hint' }, '목록에서 누르거나 끌어다 놓으면 고른 칸에 들어가요') : null,
      h('button', { class: 'btn ghost sm sbar-end', type: 'button', 'aria-pressed': String(lay.focus), title: '⌘⇧F', onclick: toggleFocus }, lay.focus ? '크게 보기 끄기' : '크게 보기'))
  }

  function setLayout(k) {
    if (k === lay.kind || !LAYOUTS[k]) return
    lay.kind = k
    lay.zoom = -1
    if (multi()) {
      termDetach()
      logDetach()
      // 칸 채우기: 전에 두었던 세션과 지금 보던 세션, 남는 칸은 앱 터미널에서 도는 다른 세션으로
      const n = layInfo().names.length
      let panes = lay.panes.filter(Boolean)
      if (sst.sid && !panes.includes(sst.sid)) panes.unshift(sst.sid)
      for (const x of sst.list) if (panes.length < n && x.live && x.term && !panes.includes(x.sid)) panes.push(x.sid)
      panes = panes.slice(0, n)
      while (panes.length < n) panes.push(null)
      lay.panes = panes
      lay.active = Math.max(0, panes.indexOf(sst.sid))
      sst.sid = panes[lay.active]
    } else {
      disposePanes()
      if (sst.data && sst.data.sid !== sst.sid) sst.data = null
      sst.sig = ''
      HF.changed('sess-head', null)
    }
    saveLay()
    applyChrome()
    renderBar()
    if (multi()) renderGrid()
    else if (sst.sid) renderChat()
    else renderChatEmpty()
    HF.go(sst.sid ? `#session-${sst.sid}` : '#sessions')
  }

  function disposePanes() {
    for (const p of lay.els) { p.term?.dispose(); p.lt?.dispose() }
    lay.els = []
    lay.splits = []
    lay.built = ''
    $('sess-grid').replaceChildren()
  }

  // 여러 칸 보기의 새로 읽기 (2초마다): 주소의 세션은 고른 칸에 (이미 다른 칸에 있으면 그 칸을 고른다)
  async function gridTick(sid) {
    if (sid && sid !== sst.sid) {
      const j = lay.panes.indexOf(sid)
      if (j >= 0) lay.active = j
      else lay.panes[lay.active] = sid
      sst.sid = sid
      saveLay()
    }
    let list = null
    try { list = await HF.api('/api/sessions') } catch { /* 그대로 */ }
    if (list) { sst.list = list; if (HF.changed('sess-list', [list, sst.sid])) renderSessList() }
    if (!multi()) return
    await loadFileCounts(lay.panes.filter(Boolean))
    renderGrid()
    markSeen(lay.panes)
    // 대화 모드인 칸: 그 세션의 대화를 새로 읽는다
    await Promise.all(lay.els.map(async (p, i) => {
      const c = p.chat
      if (!c || c.sid !== lay.panes[i]) return
      try {
        const d = await HF.api(`/api/session/activity?sid=${encodeURIComponent(c.sid)}&max=200`)
        if (p.chat === c && multi()) { c.data = d; c.rerender() }
      } catch { /* 다음에 */ }
    }))
  }

  function activatePane(i) {
    if (lay.active === i) return
    lay.active = i
    sst.sid = lay.panes[i] || null
    lay.els.forEach((p, j) => p.root.classList.toggle('on', j === i))
    HF.changed('sess-list', null)
    HF.go(sst.sid ? `#session-${sst.sid}` : '#sessions')
  }
  // 칸 i 에 세션을 둔다 (그 세션이 다른 칸에 있으면 두 칸을 맞바꾼다)
  function assignPane(i, sid) {
    const j = sid ? lay.panes.indexOf(sid) : -1
    if (j >= 0 && j !== i) lay.panes[j] = lay.panes[i] || null
    lay.panes[i] = sid || null
    lay.active = i
    sst.sid = sid || null
    saveLay()
    HF.changed('sess-list', null)
    renderGrid()
    HF.go(sid ? `#session-${sid}` : '#sessions')
  }

  function renderGrid() {
    const { h } = HF
    const info = layInfo()
    const grid = $('sess-grid')
    if (lay.built !== lay.kind) {
      disposePanes()
      lay.built = lay.kind
      grid.style.gridTemplateAreas = info.grid.map((r) => `"${r.join(' ')}"`).join(' ')
      lay.els = info.names.map((name, i) => {
        const bar = h('div', { class: 'pbar', ondblclick: (e) => { if (!e.target.closest('select, button')) toggleZoom(i) } })
        const body = h('div', { class: 'pbody' })
        // 띠 아래 얇은 줄: 도우미(다른 세션)의 답을 기다리는 중·부탁을 처리하는 중 (좁은 칸에서도 다 보이게 따로)
        const strip = h('div', { class: 'pstrip', hidden: true, 'aria-live': 'polite' })
        const root = h('div', {
          class: 'spane', style: `grid-area: ${name}`, role: 'region',
          onpointerdown: () => activatePane(i),
          ondragover: (e) => { if (e.dataTransfer.types.includes('text/x-hf-sid')) { e.preventDefault(); root.classList.add('drop') } },
          ondragleave: (e) => { if (!root.contains(e.relatedTarget)) root.classList.remove('drop') },
          ondrop: (e) => { root.classList.remove('drop'); const sid = e.dataTransfer.getData('text/x-hf-sid'); if (sid) { e.preventDefault(); assignPane(i, sid) } },
        }, bar, strip, body)
        return { root, bar, strip, body, term: null, chat: null, sig: '', barSig: '' }
      })
      grid.replaceChildren(...lay.els.map((p) => p.root), ...splitters(info))
    }
    applySizes(info)
    lay.els.forEach((p, i) => renderPane(p, i))
  }

  function toggleZoom(i) {
    lay.zoom = lay.zoom === i ? -1 : i
    renderGrid()
  }

  // 칸 위 띠에서 고를 세션: 열린 세션, 최근 끝난 세션
  let paneOpts = { list: null }
  function paneOptions() {
    if (paneOpts.list === sst.list) return paneOpts
    const label = (x) => short(x.title || x.name || x.sid.slice(0, 8), 40)
    const live = sst.list.filter((x) => x.live && x.kind !== 'auto').map((x) => ({ sid: x.sid, label: label(x) }))
    const closed = sst.list.filter((x) => !x.live && x.kind !== 'auto').slice(0, 20).map((x) => ({ sid: x.sid, label: label(x) }))
    paneOpts = { list: sst.list, live, closed, sig: JSON.stringify([live, closed]) }
    return paneOpts
  }

  function renderPane(p, i) {
    const { h } = HF
    const sid = lay.panes[i] || null
    const x = sid ? sst.list.find((s) => s.sid === sid) : null
    const zoomed = i === lay.zoom
    p.root.classList.toggle('on', i === lay.active)
    p.root.classList.toggle('zoom', zoomed)
    p.root.setAttribute('aria-label', x ? `칸 ${i + 1}: ${short(x.title || x.name || '', 40)}` : `칸 ${i + 1}`)
    // 위 띠: 상태 점, 세션 이름(누르면 다른 세션으로 바꾸는 고르기), 어디서 도는지, 크게 보기
    const opts = paneOptions()
    // 이 칸에 보일 것: 앱 터미널 세션은 터미널, 나머지는 대화
    const termId = x?.live && x.term ? x.term : null
    const codex = x?.agent === 'codex'
    const agy = x?.agent === 'agy'
    const mode = !sid || !x || x.kind === 'auto' ? 'none' : termId ? 'term' : 'chat'
    p.root.classList.toggle('ag-codex', !!x && codex)
    p.root.classList.toggle('ag-agy', !!x && agy)
    p.root.classList.toggle('ag-claude', !!x && !codex && !agy)
    const barSig = JSON.stringify([sid, x?.title, x?.name, x?.group, x?.live, x?.kind, x?.app, x?.cwd, opts.sig, zoomed, termId, mode, x?.agent, x?.model, x?.model_name, x?.waiting_on, x?.serving, sid ? fileCounts[sid] : null])
    if (barSig !== p.barSig) {
      p.barSig = barSig
      const known = [...opts.live, ...opts.closed].some((o) => o.sid === sid)
      const opt = (o) => h('option', { value: o.sid, selected: o.sid === sid || null }, o.label)
      const where = x ? (x.live ? (x.kind === 'app' ? '앱 세션' : x.app || (x.kind === 'background' ? '뒤에서 도는 세션' : '')) : '끝남') : ''
      const inner = x ? innerText(x) : []
      p.strip.hidden = !inner.length
      p.strip.classList.toggle('wait', !!x && gOf(x) === 'inner')
      p.strip.replaceChildren(h('span', { class: 'pstrip-t' }, inner.join(' · ')))
      HF.fill(p.bar,
        h('span', { class: `sdot g-${x ? gOf(x) : 'closed'}`, 'aria-hidden': 'true', title: x ? (inner.join(' · ') || GL[gOf(x)]?.[1]) : null }),
        h('select', { class: 'psel', 'aria-label': `칸 ${i + 1}에 둘 세션`, title: '이 칸에 둘 세션 바꾸기', onchange: (e) => assignPane(i, e.target.value || null) },
          h('option', { value: '', selected: !sid || null }, '빈 칸'),
          sid && !known ? h('option', { value: sid, selected: true }, x ? short(x.title || x.name || sid.slice(0, 8), 40) : sid.slice(0, 8)) : null,
          opts.live.length ? h('optgroup', { label: '열린 세션' }, opts.live.map(opt)) : null,
          opts.closed.length ? h('optgroup', { label: '최근 끝난 세션' }, opts.closed.map(opt)) : null),
        h('span', { class: 'pmeta' }, x ? [where, lastDir(x.cwd)].filter(Boolean).join(' · ') : ''),
        sid ? filesBtn(sid, 'pfiles') : null,
        sid ? h('button', { class: 'pbtn', type: 'button', 'aria-label': '새 창으로 열기', title: '새 창으로 열기', onclick: () => openWindow(sid) }, winIcon()) : null,
        h('button', { class: 'pbtn', type: 'button', 'aria-pressed': String(zoomed), 'aria-label': zoomed ? '원래 크기로' : '이 칸만 크게', title: zoomed ? '원래 크기로 (띠 더블클릭)' : '이 칸만 크게 (띠 더블클릭)', onclick: () => toggleZoom(i) }, HF.icon(zoomed ? 'shrink' : 'expand', 13)))
    }
    // 본문: 앱 터미널 화면, 대화(말풍선+입력창), 또는 안내
    const lo = mode === 'chat' && outside(x)
    const sig = JSON.stringify([sid, mode, termId, !!x, lo])
    if (sig === p.sig) { if (mode === 'chat') renderPaneChat(p); return }
    p.sig = sig
    p.body.classList.toggle('chatterm', lo)
    if (!lo) { p.lt?.dispose(); p.lt = null }
    if (mode === 'term') {
      p.chat = null
      p.body.classList.remove('pchat')
      if (p.term?.id !== termId) { p.term?.dispose(); p.term = mkTerm(termId, { focus: i === lay.active }) }
      p.body.replaceChildren(p.term.box)
      return
    }
    p.term?.dispose()
    p.term = null
    if (mode === 'chat') {
      if (!p.chat || p.chat.sid !== sid) p.chat = paneChat(p, i, sid)
      const el = chatShell(p.chat)
      p.body.classList.add('pchat')
      if (lo) {
        if (!p.lt) p.lt = mkLogTerm()
        p.lt.text = null
        p.body.replaceChildren(p.lt.box, el.asks, el.form)
      } else p.body.replaceChildren(el.msgs, el.asks, el.form)
      el.ta.value = sst.drafts[sid] || ''
      renderPaneChat(p)
      return
    }
    p.chat = null
    p.body.classList.remove('pchat')
    const btn = (label, run) => h('button', { class: 'btn sm', type: 'button', onclick: () => { activatePane(i); run() } }, label)
    const note = (text, ...btns) => h('div', { class: 'pnote' }, h('p', {}, text), h('div', { class: 'pbtns' }, btns))
    if (!sid) p.body.replaceChildren(note('세션 목록에서 누르거나 끌어다 놓으면 이 칸에 보여요.', btn('+ 새 세션', newSession)))
    else if (!x) p.body.replaceChildren(note('불러오는 중…'))
    else p.body.replaceChildren(note('다른 프로그램이 띄운 자동 호출 세션이라 여기서 볼 수 없어요.'))
  }

  // 칸 하나의 대화 (한 칸 보기의 sst 와 같은 모양)
  function paneChat(p, i, sid) {
    const c = { key: `p${i}`, sid, data: null, el: null, sig: '', askSig: null, stick: true, ac: { items: [], i: 0 }, cmds: null, cmdsFor: null }
    c.rerender = () => { if (p.chat === c) renderPaneChat(p) }
    c.refresh = () => gridTick(null)
    return c
  }
  function renderPaneChat(p) {
    const c = p.chat
    if (!c?.el) return
    if (!c.data) { if (!c.el.msgs.childElementCount) c.el.msgs.replaceChildren(HF.h('p', { class: 'sempty' }, '불러오는 중…')); return }
    const d = c.data
    const termId = d.term || null
    renderChatBody(c, d, p.lt || null)
    // 여러 칸에서는 끝난 세션의 모델·effort 고르기를 접어 둔다 (한 칸 보기에서)
    c.el.opts.hidden = true
  }

  // 칸 경계 손잡이: 이웃한 두 칸이 다른 곳마다 하나씩 (큰 칸 + 두 칸이면 오른쪽 위아래 경계는 오른쪽에만)
  function splitters(info) {
    const { grid, rows, cols } = info
    const runs = (on) => {
      const out = []
      let s = -1
      on.forEach((v, i) => { if (v && s < 0) s = i; if (!v && s >= 0) { out.push([s, i - 1]); s = -1 } })
      if (s >= 0) out.push([s, on.length - 1])
      return out
    }
    const out = []
    for (let k = 0; k < cols - 1; k++) out.push(...runs(grid.map((r) => r[k] !== r[k + 1])).map(([a, b]) => mkSplit('c', k, a, b)))
    for (let k = 0; k < rows - 1; k++) out.push(...runs(grid[k].map((x, j) => x !== grid[k + 1][j])).map(([a, b]) => mkSplit('r', k, a, b)))
    return out
  }

  // 열·줄 비율을 칸과 손잡이에 반영한다 (손잡이 자리는 calc 로 두어 창 크기가 바뀌어도 맞는다)
  function applySizes(info) {
    const z = laySizes(info)
    const grid = $('sess-grid')
    grid.style.gridTemplateColumns = z.c.map((v) => `minmax(0, ${v}fr)`).join(' ')
    grid.style.gridTemplateRows = z.r.map((v) => `minmax(0, ${v}fr)`).join(' ')
    // 트랙 i 앞까지의 길이(사이 간격 포함)와 트랙 i..j-1 의 길이
    const before = (arr, i) => `calc((100% - ${(arr.length - 1) * GAP}px) * ${sum(arr, 0, i) / sum(arr)} + ${i * GAP}px)`
    const span = (arr, i, j) => `calc((100% - ${(arr.length - 1) * GAP}px) * ${sum(arr, i, j) / sum(arr)} + ${(j - i - 1) * GAP}px)`
    for (const sp of lay.splits) {
      const [main, cross] = sp.axis === 'c' ? [z.c, z.r] : [z.r, z.c]
      // 손잡이는 트랙 k 바로 뒤의 간격 자리
      const along = `calc((100% - ${(main.length - 1) * GAP}px) * ${sum(main, 0, sp.k + 1) / sum(main)} + ${sp.k * GAP}px)`
      const start = before(cross, sp.a)
      const size = span(cross, sp.a, sp.b + 1)
      Object.assign(sp.el.style, sp.axis === 'c' ? { left: along, top: start, height: size, width: `${GAP}px` } : { top: along, left: start, width: size, height: `${GAP}px` })
      sp.el.setAttribute('aria-valuenow', String(Math.round((100 * main[sp.k]) / (main[sp.k] + main[sp.k + 1]))))
    }
  }

  function mkSplit(axis, k, a, b) {
    const el = HF.h('div', {
      class: `gsplit ${axis === 'c' ? 'v' : 'h'}`, role: 'separator', tabindex: '0',
      'aria-orientation': axis === 'c' ? 'vertical' : 'horizontal', 'aria-valuemin': '10', 'aria-valuemax': '90',
      'aria-label': axis === 'c' ? '왼쪽·오른쪽 칸 크기' : '위·아래 칸 크기', title: '끌어서 크기 바꾸기, 더블클릭하면 같은 크기',
    })
    // frac: 앞 칸이 두 칸 합에서 차지하는 몫 (10%~90%)
    const set = (frac) => {
      const info = layInfo()
      const z = laySizes(info)
      const arr = (axis === 'c' ? z.c : z.r).slice()
      const pair = arr[k] + arr[k + 1]
      arr[k] = pair * Math.min(0.9, Math.max(0.1, frac))
      arr[k + 1] = pair - arr[k]
      lay.sizes[lay.kind] = axis === 'c' ? { c: arr, r: z.r } : { c: z.c, r: arr }
      applySizes(info)
    }
    const cur = () => { const z = laySizes(layInfo()); const arr = axis === 'c' ? z.c : z.r; return arr[k] / (arr[k] + arr[k + 1]) }
    el.addEventListener('pointerdown', (e) => {
      e.preventDefault()
      el.setPointerCapture(e.pointerId)
      const grid = $('sess-grid')
      el.classList.add('drag')
      grid.classList.add('dragging')
      const z = laySizes(layInfo())
      const arr = axis === 'c' ? z.c : z.r
      const rect = grid.getBoundingClientRect()
      const avail = (axis === 'c' ? rect.width : rect.height) - (arr.length - 1) * GAP
      const start = (axis === 'c' ? rect.left : rect.top) + (avail * sum(arr, 0, k)) / sum(arr) + k * GAP
      const pairPx = (avail * (arr[k] + arr[k + 1])) / sum(arr)
      const move = (ev) => set(((axis === 'c' ? ev.clientX : ev.clientY) - start - GAP / 2) / pairPx)
      const up = () => {
        el.classList.remove('drag')
        grid.classList.remove('dragging')
        el.removeEventListener('pointermove', move)
        el.removeEventListener('pointerup', up)
        el.removeEventListener('pointercancel', up)
        saveLay()
      }
      el.addEventListener('pointermove', move)
      el.addEventListener('pointerup', up)
      el.addEventListener('pointercancel', up)
    })
    el.addEventListener('dblclick', () => { set(0.5); saveLay() })
    el.addEventListener('keydown', (e) => {
      const d = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[e.key]
      if (!d) return
      e.preventDefault()
      set(cur() + d * 0.05)
      saveLay()
    })
    lay.splits.push({ el, axis, k, a, b })
    return el
  }

  async function openInTerm(sid) {
    const el = sst.el
    try {
      const q = await HF.api('/api/term/start', { resume: sid, model: el?.model.value || undefined, effort: el?.effort.value || undefined })
      HF.toast('앱 터미널에서 이어 열었어요')
      HF.changed('sess-head', null)
      sessions.tick(sst.sid)
    } catch (e) { HF.toast(e.message) }
  }

  async function hostAct(what, done) {
    try { await HF.api(`/api/host/${what}`, { sid: sst.sid }); HF.toast(done); HF.changed('sess-head', null) } catch (e) { HF.toast(e.message) }
  }

  async function sendSay(c = sst) {
    const el = c.el
    const sid = c.sid
    const text = el?.ta.value.trim()
    if (!sid || !text) return
    const p = { text, state: 'sending', at: Date.now() }
    ;(sst.pending[sid] ||= []).push(p)
    el.ta.value = ''
    el.ac.hidden = true
    setDraft(sid, '')
    c.stick = true
    c.sig = ''
    c.rerender()
    try {
      // 모델·effort 는 끝난 세션을 다시 열 때만 쓴다 (앱 세션은 /model·/effort)
      const closed = c.data && !c.data.live
      const r = await HF.api('/api/session/say', { sid, text, model: (closed && el.model.value) || undefined, effort: (closed && el.effort.value) || undefined })
      p.state = 'sent'
      p.via = r.via
      p.started = !!r.started
      if (r.started) HF.toast('끝난 세션을 앱 터미널로 이어 열고 보냈어요')
    } catch (e) {
      p.state = 'failed'
      p.error = e.message
      p.at = Date.now()
      // 못 보낸 말은 입력창이 비어 있으면 되돌려 둔다 (다시 보내기 쉽게, 앱을 다시 켜도 남게)
      if (!sst.drafts[sid]) {
        setDraft(sid, text)
        if (c.sid === sid && el && !el.ta.value) el.ta.value = text
      }
    }
    c.sig = ''
    if (c.sid === sid) c.rerender()
  }

  // 이 앱에서 본 세션: "나를 기다리는 일"의 "일을 마쳤어요"를 지운다 (창이 앞에 있을 때만 본 것으로)
  function markSeen(sids) {
    if (document.visibilityState !== 'visible' || !document.hasFocus()) return
    let seen = {}
    try { seen = JSON.parse(localStorage.getItem('hfseen') || '{}') } catch { /* 처음 */ }
    const now = Math.floor(Date.now() / 1000)
    for (const sid of sids) if (sid) seen[sid] = now
    // 오래된 것은 지운다 (이틀)
    for (const k of Object.keys(seen)) if (now - seen[k] > 2 * 86400) delete seen[k]
    try { localStorage.setItem('hfseen', JSON.stringify(seen)) } catch { /* 못 적어도 됨 */ }
  }

  // 한 칸 보기에서 보는 세션을 바꾼다 (쓰던 말은 세션별로 남기고, 입력창은 새 세션 것으로)
  function switchSession(sid) {
    if (sid === sst.sid) return
    if (sst.el && sst.sid) setDraft(sst.sid, sst.el.ta.value)
    sst.sid = sid
    sst.data = null
    sst.sig = ''
    sst.askSig = null
    sst.stick = true
    HF.changed('sess-head', null)
    if (sid) { renderChat(); sst.el.ta.value = sst.drafts[sid] || ''; sst.el.model.value = ''; sst.el.effort.value = '' } else renderChatEmpty()
  }

  // 작업대에서 세션을 끌어 화면 오른쪽·아래에 놓으면: 지금 세션 옆에 칸을 하나 더 (한 칸 → 두 칸, 좌우 두 칸 → 세 칸, 그 밖엔 마지막 칸에)
  function splitWith(sid, dir) {
    if (!sid) return
    const cur = sst.sid
    if (!multi()) {
      if (!cur || cur === sid) { HF.go(`#session-${sid}`); return }
      lay.panes = [cur, sid]
      setLayout(dir === 'down' ? '2r' : '2c')
      return
    }
    if (lay.panes.includes(sid)) { activatePane(lay.panes.indexOf(sid)); return }
    if (lay.kind === '2c' && dir !== 'down') {
      lay.panes = [...lay.panes.filter(Boolean), sid]
      setLayout('3c')
      return
    }
    assignPane(layInfo().names.length - 1, sid)
  }

  const sessions = {
    newSession: () => newSession(),
    split: (sid, dir) => splitWith(sid, dir),
    multi: () => multi(),
    presets: () => managePresets(),
    diff: (sid) => openDiff(sid, sst.list.find((x) => x.sid === sid)?.title || ''),
    // 주소가 바뀌자마자 (읽는 중인 차례를 기다리지 않고) 보는 세션을 바꾼다: 입력창이 지난 세션에 보내지 않게
    select(sid) {
      if (!lay.init || multi()) return
      switchSession(sid)
    },
    async tick(sid) {
      if (!lay.init) { lay.init = true; applyChrome(); renderBar(); if (!sid && !multi() && !sst.el) renderChatEmpty() }
      if (multi()) return gridTick(sid)
      switchSession(sid)
      let list = null
      try { list = await HF.api('/api/sessions') } catch { /* 그대로 */ }
      if (list) { sst.list = list; if (HF.changed('sess-list', [list, sst.sid])) renderSessList() }
      if (!sid) return
      let d
      try { d = await HF.api(`/api/session/activity?sid=${encodeURIComponent(sid)}&max=200`) } catch { return }
      if (sid !== sst.sid) return
      sst.data = d
      await loadFileCounts([sid])
      renderChat()
      markSeen([sid])
    },
  }

  // ── 설정 ──
  // [MCP 연결]: Claude Code 에 이 앱의 작업 기록 도구를 MCP 서버로 등록한다 (claude mcp add / remove).
  let mcp = null // 마지막으로 읽은 연결 상태
  let mcpAt = 0
  let mcpBusy = false
  const MCP_STATE = {
    connected: ['on', '연결됨', '새로 여는 Claude Code 세션마다 이 앱의 작업 기록 도구가 함께 떠요.'],
    elsewhere: ['warn', '다른 곳을 가리킴', '같은 이름(hudson-fleet)이 다른 실행 파일로 등록돼 있어요. 앱을 옮겼거나 개발용으로 등록한 것일 수 있어요. [다시 연결]을 누르면 이 앱으로 바꿔요.'],
    none: ['off', '연결 안 됨', '연결하면 Claude Code 세션이 일을 시작하고 끝낼 때마다 이 앱에 기록해요. 현황의 최근 작업, 남은 작업, 프로젝트 흐름이 여기서 채워져요.'],
    no_claude: ['off', 'Claude Code 를 찾지 못함', ''],
  }

  let mcpReq = null // 묻는 중인 요청 (한 번에 하나만)
  async function loadMcp(force, maxAge = 30000) {
    // claude mcp get 은 Claude Code 를 한 번 띄워 0.5초쯤 걸리므로 자주 묻지 않는다 (설정 화면 30초, 그 밖 5분)
    if (!force && mcp && Date.now() - mcpAt < maxAge) return
    if (mcpReq) { await mcpReq; if (!force) return }
    mcpReq = (async () => {
      try { mcp = await HF.api('/api/mcp', null, { timeout: 30000 }); mcpAt = Date.now() } catch { /* 그대로 */ } finally { mcpReq = null }
    })()
    return mcpReq
  }

  async function mcpDot() {
    await loadMcp(false, 300000)
    const dot = document.getElementById('mcp-dot')
    if (!dot || !mcp) return
    // 설정 메뉴 옆 점: 연결 안 됐을 때만 주황
    dot.hidden = mcp.state === 'connected'
    dot.title = MCP_STATE[mcp.state]?.[1] || ''
  }

  async function mcpAction(action) {
    if (action === 'disconnect') {
      const yes = await HF.ask({
        title: 'MCP 연결을 끊을까요?',
        body: '새로 여는 Claude Code 세션부터 작업 기록 도구가 빠져요. 이미 쌓인 기록은 그대로 남아요.\n실행할 명령: claude mcp remove --scope user hudson-fleet',
        ok: '연결 끊기', danger: true,
      })
      if (!yes) return
    } else {
      const yes = await HF.ask({
        title: 'Claude Code 에 MCP 를 등록할까요?',
        body: `Claude Code 사용자 설정(~/.claude.json)의 MCP 목록에 한 줄을 더해요. 다른 설정은 바꾸지 않아요.\n실행할 명령: claude mcp add --scope user hudson-fleet -- ${mcp?.command || '<이 앱> mcp'}`,
        ok: mcp?.state === 'elsewhere' ? '다시 연결' : 'MCP 연결',
      })
      if (!yes) return
    }
    mcpBusy = true
    renderSettings()
    try {
      mcp = await HF.api('/api/mcp', { action })
      mcpAt = Date.now()
      HF.toast(action === 'connect' ? 'MCP 를 연결했어요. 이미 열린 세션은 /mcp 에서 다시 연결하거나 새로 열면 기록돼요.' : 'MCP 연결을 끊었어요')
    } catch (e) {
      HF.toast(e.message)
      await loadMcp(true)
    }
    mcpBusy = false
    renderSettings()
    mcpDot()
  }

  let dirs = null
  function renderSettings() {
    const { h } = HF
    const box = document.getElementById('settings-mcp')
    if (!box) return
    if (!mcp) {
      box.replaceChildren(h('h2', { id: 'settings-mcp-title' }, 'Claude Code MCP 연결'), h('p', { class: 'sub' }, '확인 중…'))
      return
    }
    const [tone, label, text] = MCP_STATE[mcp.state] || ['off', mcp.state, '']
    const btn = (action, name, cls) => h('button', { class: cls, type: 'button', disabled: mcpBusy || mcp.state === 'no_claude', onclick: () => mcpAction(action) }, mcpBusy ? '처리 중…' : name)
    const acts = mcp.state === 'connected'
      ? [btn('connect', '다시 연결', 'btn ghost'), btn('disconnect', '연결 끊기', 'btn ghost')]
      : mcp.state === 'elsewhere'
        ? [btn('connect', '다시 연결', 'btn'), btn('disconnect', '연결 끊기', 'btn ghost')]
        : [btn('connect', 'MCP 연결', 'btn')]
    const sig = JSON.stringify([mcp, mcpBusy])
    if (!HF.changed('settings-mcp', sig)) return
    box.replaceChildren(
      h('div', { class: 'dhead' }, h('h2', { id: 'settings-mcp-title' }, 'Claude Code MCP 연결'), h('span', { class: `pill mcp-${tone}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), label)),
      h('p', { class: 'mcp-text' }, mcp.state === 'no_claude' ? mcp.message : text),
      h('dl', { class: 'meta' },
        h('div', {}, h('dt', {}, '등록 이름'), h('dd', { class: 'mono' }, mcp.name)),
        h('div', {}, h('dt', {}, '이 앱의 명령'), h('dd', { class: 'mono' }, mcp.command)),
        mcp.current && mcp.current !== mcp.command ? h('div', {}, h('dt', {}, '지금 등록된 명령'), h('dd', { class: 'mono' }, mcp.current)) : null,
        mcp.check ? h('div', {}, h('dt', {}, 'Claude Code 확인'), h('dd', {}, mcp.healthy ? `실행 확인됨 (${mcp.check})` : mcp.check)) : null,
        mcp.scope ? h('div', {}, h('dt', {}, '범위'), h('dd', {}, mcp.scope)) : null),
      h('div', { class: 'acts' }, acts),
      h('details', { class: 'tmore' }, h('summary', {}, '무엇을 하나요'),
        h('ul', {},
          h('li', {}, '앱을 깔거나 올린 뒤 켤 때 저절로 연결해요 (등록이 없거나 지워진 앱을 가리킬 때). [연결 끊기] 를 누르면 그 뒤로는 저절로 다시 연결하지 않아요.'),
          h('li', {}, 'Antigravity(agy)가 깔려 있으면 그 전역 MCP 설정(~/.gemini/config/mcp_config.json)에도 같이 등록해요. Codex 는 앱에서 띄울 때마다 붙여서 등록할 것이 없어요.'),
          h('li', {}, '연결: claude mcp add --scope user hudson-fleet -- (이 앱) mcp. 같은 이름이 있으면 먼저 지우고 다시 등록해요.'),
          h('li', {}, '그 뒤 Claude Code 가 세션마다 이 앱을 창 없이 기록 도구로 띄워요 (표준 입출력). 기록은 이 Mac 의 앱 DB 에만 쌓여요.'),
          h('li', {}, '도구 이름은 mcp__hudson-fleet__task_start 처럼 보여요.'),
          h('li', {}, '연결 끊기: claude mcp remove --scope user hudson-fleet. 쌓인 기록은 지우지 않아요.'))))
  }

  // 설정 → 터미널 글자: 크기·글꼴(영문·한글·대화창처럼)·줄 맞춤·줄 간격·바탕과 미리보기 (앱 터미널 화면에 바로 적용)
  // 내 말 줄은 Claude Code 처럼 바탕에 맞는 띠 (어둡게: 진한 회색, 밝게: 옅은 회색)
  const lookSample = (light) => `\x1b[48;5;${light ? 254 : 237}m❯ 글꼴을 마음껏 바꾸게 해 줘 \x1b[0m\r\n\r\n`
    + '⏺ 한글과 English 가 섞인 글도 읽기 편하게 보여요.\r\n'
    + '  \x1b[2m⎿  Read ui/fleet.js (12 lines)\x1b[0m\r\n\r\n'
    + '\x1b[38;5;173m✻ 다듬는 중…\x1b[0m \x1b[2m(3s · esc to interrupt)\x1b[0m'
  let lookPrev = null
  function renderTermLook() {
    const { h } = HF
    const box = document.getElementById('settings-term')
    if (!box) return
    const l = termLook()
    if (!fontList && !fontReq) loadFonts().then(() => renderTermLook())
    if (!HF.changed('settings-term', JSON.stringify([l, fontList?.length || 0, fontNote])) && box.childElementCount) return
    const seg = (name, items, on, pick) => h('div', { class: 'tlseg', role: 'group', 'aria-label': name }, items.map(([label, v]) => h('button', { type: 'button', class: on(v) ? 'on' : null, 'aria-pressed': String(on(v)), onclick: () => pick(v) }, label)))
    const prev = h('div', { class: 'tprev', 'aria-hidden': 'true' })
    try { lookPrev?.dispose() } catch { /* 이미 */ }
    lookPrev = null
    if (window.Terminal) {
      const T = new window.Terminal({ ...lookOpts(l), cols: 72, rows: 6, cursorBlink: false, disableStdin: true, scrollback: 0 })
      lookPrev = T
      // 미리보기에는 입력창이 없으니 대화창처럼이면 모든 줄을 푼다
      if (l.font === 'chat') T.onRender(() => { for (const el of prev.querySelector('.xterm-rows')?.children || []) el.classList.add('hf-free') })
      faceReady.then(() => requestAnimationFrame(() => { if (lookPrev !== T) return; T.open(prev); T.write(lookSample(l.light)) }))
    }
    HF.fill(box,
      h('h2', { id: 'settings-term-title' }, '터미널 글자'),
      h('p', { class: 'sub' }, '앱 터미널(Claude Code·Codex) 화면의 글자예요. 이 Mac 에 깔린 글꼴에서 골라요. 바꾸면 열린 터미널에 바로 적용되고 이 창에 기억해요.'),
      h('dl', { class: 'meta' },
        // Mac 앱에서만: 그리는 방식. 바꾸면 화면을 새로 연다 (터미널 안의 프로그램은 그대로)
        tauriInvoke ? h('div', {}, h('dt', {}, '그리는 방식'), h('dd', {}, seg('그리는 방식', [['네이티브 (Ghostty)', 'native'], ['웹', 'web']], (v) => (nativeWanted() ? 'native' : 'web') === v, (v) => {
          try { localStorage.setItem('hfdraw', v) } catch { /* 이 창만 */ }
          location.reload()
        }))) : null,
        h('div', {}, h('dt', {}, '글자 크기'), h('dd', {}, h('div', { class: 'tlseg', role: 'group', 'aria-label': '글자 크기' },
          h('button', { type: 'button', 'aria-label': '글자 작게', disabled: l.size <= 11, onclick: () => setLook({ size: l.size - 1 }) }, '−'),
          h('span', { class: 'tlnum' }, `${l.size}px`),
          h('button', { type: 'button', 'aria-label': '글자 크게', disabled: l.size >= 22, onclick: () => setLook({ size: l.size + 1 }) }, '+')))),
        h('div', {}, h('dt', {}, h('label', { for: 'tl-font' }, '글꼴')), h('dd', {}, mainFontSelect(l, { id: 'tl-font', class: 'tlsel' }))),
        h('div', {}, h('dt', {}, h('label', { for: 'tl-ko' }, '한글 글꼴')), h('dd', {}, koFontSelect(l, { id: 'tl-ko', class: 'tlsel' }))),
        h('div', {}, h('dt', {}, '한글 크기'), h('dd', {}, h('div', { class: 'tlseg', role: 'group', 'aria-label': '한글 크기', title: '한글이 띄어 보이면 키우고, 겹치면 줄여요 (칸 맞춤일 때)' },
          h('button', { type: 'button', 'aria-label': '한글 작게', disabled: l.koPct <= 80, onclick: () => setLook({ koPct: l.koPct - 5 }) }, '−'),
          h('span', { class: 'tlnum' }, `${l.koPct}%`),
          h('button', { type: 'button', 'aria-label': '한글 크게', disabled: l.koPct >= 150, onclick: () => setLook({ koPct: l.koPct + 5 }) }, '+')))),
        h('div', {}, h('dt', {}, '줄 간격'), h('dd', {}, seg('줄 간격', GAPS, (g) => l.gap === g, (g) => setLook({ gap: g })))),
        h('div', {}, h('dt', {}, '바탕'), h('dd', {}, seg('바탕', [['어둡게', false], ['밝게', true]], (v) => l.light === v, (v) => setLook({ light: v }))))),
      prev,
      tauriInvoke && nativeWanted() ? h('p', { class: 'sub' }, '네이티브: Ghostty 엔진이 터미널을 앱에서 바로 그려 큰 출력이 웹보다 몇 배 빨라요. 한글은 한글 글꼴로 저절로 두 칸에 맞춰요 (한글 크기·대화창처럼은 웹에서만). 미리보기는 웹 방식이에요. 이상하면 웹으로 바꿔요.') : null,
      h('p', { class: 'sub' }, '고정폭 글꼴은 터미널처럼 칸을 맞춰 찍어요 (한글이 띄어 보이면 한글 크기를 키우고, 겹치면 줄여요).'),
      l.font === 'chat' ? h('p', { class: 'sub' }, '일반 글꼴은 편법으로 입력창 위의 글만 대화창처럼 흐르게 해요. 표·오른쪽 정렬·선 길이 같은 칸 정렬이 깨질 수 있고, 그 줄을 마우스로 고르면 고른 자리가 조금 어긋나요. 이때는 GPU 대신 웹 페이지 방식으로 그려 조금 무거워요.') : null,
      fontNote ? h('p', { class: 'sub' }, fontNote) : null,
      l.light ? h('p', { class: 'sub' }, 'Claude Code·Codex 는 터미널을 열 때 바탕색을 보고 색을 정해요. 밝게로 바꾼 뒤 새로 연 터미널부터 색이 바탕에 맞아요 (Claude Code 테마가 auto 일 때).') : null,
      h('div', { class: 'acts' },
        h('button', { class: 'btn ghost', type: 'button', disabled: JSON.stringify(l) === JSON.stringify(LOOK), onclick: () => setLook({ ...LOOK }) }, '처음대로'),
        h('button', { class: 'btn quiet', type: 'button', title: '새로 깐 글꼴이 목록에 없으면', onclick: () => loadFonts(true).then(() => { HF.changed('settings-term', null); renderTermLook() }) }, '글꼴 목록 새로 읽기')))
  }


  // 설정 → 업데이트: GitHub 의 새 버전을 받아 확인하고 바꿔 끼운 뒤 다시 켠다 (앱 터미널은 이어짐)
  let updBusy = false
  async function renderUpdate(force = false) {
    const { h } = HF
    const box = document.getElementById('settings-update')
    if (!box) return
    let u
    try { u = await HF.api('/api/update', null, { local: true }) } catch { return }
    const sig = JSON.stringify([u, updBusy])
    if (!force && (HF.handsOn(box) || !HF.changed('settings-update', sig)) && box.childElementCount) return
    HF.changed('settings-update', sig)
    const PH = { downloading: '새 버전을 받는 중…', verifying: '받은 앱을 확인하는 중… (확인 값·서명)', installing: '새 앱을 놓는 중…', restarting: '앱을 다시 켜는 중… 잠시 뒤 새 창이 떠요', done: '바꿔 끼웠어요' }
    const working = ['downloading', 'verifying', 'installing', 'restarting'].includes(u.phase)
    const pill = working ? ['warn', '업데이트하는 중'] : u.newer ? ['warn', `새 버전 ${u.latest}`] : u.latest ? ['on', '최신 버전이에요'] : ['off', '확인 전']
    const op = async (o) => {
      updBusy = true; renderUpdate(true)
      try { await HF.api('/api/update', { op: o }, { local: true, timeout: 30000 }) } catch (e) { HF.toast(e.message) } finally { updBusy = false; renderUpdate(true) }
    }
    const day = (s) => (s ? s.slice(0, 10) : '')
    HF.fill(box,
      h('div', { class: 'dhead' }, h('h2', { id: 'settings-update-title' }, '업데이트'), h('span', { class: `pill mcp-${pill[0]}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), pill[1])),
      h('p', { class: 'mcp-text' }, u.newer
        ? `새 버전이 나왔어요 (v${u.latest}${u.published ? ` · ${day(u.published)}` : ''}). [업데이트] 를 누르면 받아서 확인한 뒤 바꿔 끼우고 앱을 다시 켜요. 앱 터미널 세션은 그대로 이어져요.`
        : '6시간마다 GitHub 에서 새 버전을 확인해요. 새 버전이 나오면 여기와 사이드바 아래에 알려요.'),
      h('dl', { class: 'meta' },
        h('div', {}, h('dt', {}, '지금 버전'), h('dd', { class: 'mono' }, `v${u.current}`)),
        u.latest ? h('div', {}, h('dt', {}, '최신 버전'), h('dd', { class: 'mono' }, `v${u.latest}`)) : null,
        u.checked_at ? h('div', {}, h('dt', {}, '마지막 확인'), h('dd', {}, HF.when ? HF.when(u.checked_at) : u.checked_at)) : null),
      working || u.phase === 'done' ? h('div', { class: 'rbig warn', role: 'status' }, h('span', { class: 'rdot warn', 'aria-hidden': 'true' }), PH[u.phase]) : null,
      u.error ? h('p', { class: 'rerr', role: 'alert' }, u.error) : null,
      u.check_error && !u.latest ? h('p', { class: 'rerr' }, u.check_error) : null,
      u.newer && u.blocked ? h('p', { class: 'rerr' }, u.blocked) : null,
      h('div', { class: 'acts' },
        u.newer && !u.blocked ? h('button', { class: 'btn', type: 'button', disabled: updBusy || working, onclick: async () => {
          if (await HF.ask({ title: `v${u.latest} 버전으로 업데이트할까요?`, body: '새 버전을 받아 확인 값과 서명을 확인한 뒤, 앱을 껐다가 새 앱으로 다시 켜요. 앱 터미널 세션은 끊기지 않아요.', ok: '업데이트' })) op('install')
        } }, working ? '업데이트하는 중…' : '업데이트') : null,
        h('button', { class: 'btn ghost', type: 'button', disabled: updBusy || working, onclick: () => op('check') }, updBusy && !working ? '확인하는 중…' : '다시 확인'),
        u.page ? h('a', { class: 'btn quiet', href: u.page, target: '_blank', rel: 'noopener' }, '릴리스 페이지') : null),
      u.newer && u.notes ? h('details', { class: 'tmore' }, h('summary', {}, `v${u.latest} 에서 바뀐 것`), h('div', { class: 'updnotes' }, HF.md(u.notes))) : null)
  }

  // 설정 → 다른 컴퓨터: 카드는 지금 상태만 (붙는 컴퓨터 · 이 Mac 에 연결한 기기). 잇는 일은 연결 코드 하나로:
  // 이 Mac 이 [기기 연결하기] 로 코드를 만들고, 붙는 Mac 은 [다른 Mac 더하기] 에 붙여 넣기만 한다
  let remoteView = null
  let remoteBusy = null
  const remoteOp = (args) => HF.api('/api/remote/op', args, { timeout: 60000 })
  // 원격 기기(연결 코드로 붙은 다른 기기·휴대폰 주소)로 이 화면을 열면 서버가 막는다 (403: 이 Mac 에서만) → 그 까닭을 카드에 보인다
  let remoteDenied = null
  async function loadRemote() {
    try { remoteView = await HF.api('/api/remote'); remoteDenied = null } catch (e) { if (/이 Mac 에서만/.test(e.message)) { remoteView = null; remoteDenied = e.message } }
    return remoteView
  }
  async function copyText(text) { try { await navigator.clipboard.writeText(text); HF.toast('복사했어요') } catch { HF.toast('복사하지 못했어요. 글을 골라 복사해 주세요') } }
  const VIA = { relay: '중계 서버', url: '휴대폰용 주소', gate: '같은 망' }
  const ROUTE = { lan: '집 안으로', wan: '바깥으로' }
  function codeBox(label, text) {
    const { h } = HF
    return h('div', { class: 'rcode' },
      h('div', { class: 'rcodeh' }, h('span', {}, label), h('button', { class: 'btn quiet sm', type: 'button', onclick: () => copyText(text) }, '복사')),
      h('pre', {}, text))
  }
  // 중계 연결 상태 → [색, 짧은 말, 자세한 말]
  function relayState(R, now) {
    if (!R) return null
    if (R.state === 'on') { const m = Math.max(0, Math.round((now - R.since) / 60)); return ['on', `연결됨 · ${m < 1 ? '방금' : m < 60 ? `${m}분째` : `${Math.floor(m / 60)}시간째`}`] }
    if (R.state === 'connecting') return ['off', '붙는 중…']
    if (R.state === 'retry') return ['warn', `다시 잇는 중${R.retry_at ? ` (${Math.max(0, R.retry_at - now)}초 뒤)` : ''}`, R.error]
    return ['off', '꺼짐']
  }
  // 입력 칸: 값은 ctx.data 에 둔다 (단계를 다시 그려도 남게)
  function rField(ctx, key, label, attrs = {}, note = null) {
    const { h } = HF
    const { multiline, ...rest } = attrs
    const el = h(multiline ? 'textarea' : 'input', { ...rest, id: `rw-${key}`, oninput: (e) => { ctx.data[key] = e.target.value } })
    if (ctx.data[key] == null && attrs.value != null) ctx.data[key] = String(attrs.value)
    el.value = ctx.data[key] ?? ''
    return h('label', { class: 'rfield', for: `rw-${key}` }, h('span', {}, label), el, note ? h('small', {}, note) : null)
  }

  // 단계별 안내 창. steps: [{ label, skip?(ctx), view(ctx) → { title, text?, body?, primary?: { label, run → true(다음)·숫자(그 단계)·그 밖(머묾) }, extra?, live?, noBack? } }]
  function wizard({ title, steps, start = 0, data = {} }) {
    const { h } = HF
    const dlg = h('dialog', { class: 'rwiz', 'aria-label': title })
    document.body.append(dlg)
    const ctx = { i: start, v: remoteView, busy: false, err: null, data }
    let timer = null
    const visible = () => steps.map((_, i) => i).filter((i) => !steps[i].skip?.(ctx))
    ctx.go = (i) => { ctx.i = i; ctx.err = null; draw(true) }
    ctx.next = () => { const vis = visible(); const k = vis.indexOf(ctx.i); if (k >= 0 && k < vis.length - 1) ctx.go(vis[k + 1]); else ctx.close() }
    ctx.close = () => { clearInterval(timer); try { dlg.close() } catch { /* 이미 */ } dlg.remove(); renderRemote(true) }
    ctx.reload = async () => { ctx.v = await loadRemote(); draw() }
    ctx.run = async (fn) => {
      ctx.busy = true; ctx.err = null; draw()
      let r
      try { r = await fn() } catch (e) { ctx.err = e.message }
      ctx.busy = false
      if (!dlg.isConnected) return
      if (r === true) ctx.next(); else if (typeof r === 'number') ctx.go(r); else draw()
    }
    ctx.draw = draw
    function draw(focus = false) {
      const vis = visible()
      const k = vis.indexOf(ctx.i)
      const out = steps[ctx.i].view(ctx)
      const stepper = ctx.data.way && vis.length > 2 ? h('ol', { class: 'rsteps' }, vis.map((idx, n) => h('li', { class: n < k ? 'done' : n === k ? 'now' : '' },
        h('span', { class: 'rnum', 'aria-hidden': 'true' }, n < k ? HF.icon('check', 12) : String(n + 1)), h('span', {}, steps[idx].label)))) : null
      const primary = out.primary ? h('button', { class: `btn${out.primary.danger ? ' danger' : ''}`, type: 'button', title: '⌘+Enter', disabled: ctx.busy || !!out.primary.disabled, onclick: () => ctx.run(out.primary.run) },
        ctx.busy ? (out.primary.busy || '하는 중…') : out.primary.label) : null
      const back = k > 0 && !out.noBack ? h('button', { class: 'btn quiet', type: 'button', disabled: ctx.busy, onclick: () => ctx.go(vis[k - 1]) }, '이전') : null
      HF.fill(dlg,
        h('div', { class: 'rwizh' }, h('span', {}, title), h('button', { class: 'rwizx', type: 'button', 'aria-label': '닫기', onclick: ctx.close }, '×')),
        stepper,
        h('div', { class: 'rwizb' }, h('h3', {}, out.title), out.text ? h('p', { class: 'rwizt' }, out.text) : null, ...(out.body || []).flat(), ctx.err ? h('p', { class: 'rerr', role: 'alert' }, ctx.err) : null),
        primary || back || out.extra ? h('div', { class: 'rwizf' }, back, h('span', { class: 'grow' }), ...(out.extra || []), primary) : null)
      if (focus) (dlg.querySelector('.rwizb input, .rwizb textarea, .rchoice button') || primary || dlg.querySelector('.rwizx'))?.focus()
      clearInterval(timer)
      // 상태를 보는 단계는 2초마다 새로 (칸에 적는 중이면 건너뜀)
      if (out.live) timer = setInterval(async () => { if (ctx.busy || document.activeElement?.matches?.('.rwiz input, .rwiz textarea')) return; ctx.v = await loadRemote(); if (dlg.isConnected) draw() }, 2000)
    }
    dlg.addEventListener('cancel', (e) => { e.preventDefault(); ctx.close() })
    draw(true)
    dlg.showModal()
    return ctx
  }

  // [다른 Mac 더하기]: 그 Mac 이 만든 연결 코드를 붙여 넣으면 끝
  function addPeerWizard() {
    const { h } = HF
    wizard({
      title: '다른 Mac 더하기',
      steps: [
        { label: '연결 코드', view: (ctx) => ({
          title: '연결 코드를 붙여 넣어요',
          text: '그 Mac 의 hudson-fleet → 설정 → 다른 컴퓨터 → [기기 연결하기] 에서 만든 연결 코드예요. 붙으면 그 Mac 의 세션·터미널·작업을 이 앱의 새 창으로 열어요.',
          body: [rField(ctx, 'code', '연결 코드', { multiline: true, rows: 4, placeholder: 'hudson-fleet://pair?…', spellcheck: 'false' }),
            ctx.data.failed && ctx.data.via === 'gate' ? h('p', { class: 'sub' }, '같은 망 코드는 그 Mac 과 같은 와이파이·회사망에서만 붙어요. 밖에서 붙으려면 그 Mac 에서 중계 서버로 연결 코드를 만들어요.') : null,
            ctx.data.failed && ctx.data.via !== 'url' && ctx.data.via !== 'gate' ? rField(ctx, 'addr', '그 Mac 의 주소', { type: 'text', spellcheck: 'false', autocomplete: 'off' }, '밖에서 붙으면 같은 네트워크 이름(.local)이 안 닿아요. 공유기·VPN 주소로 바꿔 다시 붙어 보세요') : null],
          primary: { label: ctx.data.failed ? '다시 붙기' : '붙기', busy: '붙는 중…', run: async () => {
            const code = (ctx.data.code || '').trim()
            if (!code) throw new Error('연결 코드를 붙여 넣어 주세요')
            // 코드를 바꿨으면 새로 더하고, 주소만 바꿨으면 그 주소로
            if (ctx.data.pid && ctx.data.used !== code) { await remoteOp({ op: 'remove', id: ctx.data.pid }); ctx.data.pid = null; ctx.data.failed = false; ctx.data.addr = null }
            if (!ctx.data.pid) {
              const p = await remoteOp({ op: 'add', name: '', target: code })
              const wan = (p.routes || []).find((x) => x.kind === 'wan')
              Object.assign(ctx.data, { pid: p.id, used: code, via: p.via || 'direct', shown: p.name, addr: p.via === 'gate' ? (wan ? `${wan.host}:${wan.port}` : '') : p.ssh_port ? `${p.target}:${p.ssh_port}` : p.target })
            } else if (ctx.data.addr?.trim()) {
              await remoteOp({ op: 'update', id: ctx.data.pid, target: ctx.data.addr.trim() })
            }
            try {
              const r = await remoteOp({ op: 'connect', id: ctx.data.pid })
              ctx.data.url = r.url
              return 1
            } catch (e) { ctx.data.failed = true; throw e }
          } },
        }) },
        { label: '완료', view: (ctx) => ({
          title: '붙었어요',
          text: `${ctx.data.shown || '그 Mac'} 의 화면을 이 앱 창으로 열 수 있어요. 다음부터는 설정 → 다른 컴퓨터에서 [열기] 를 눌러요.`,
          noBack: true,
          extra: [h('button', { class: 'btn quiet', type: 'button', onclick: () => ctx.close() }, '닫기')],
          primary: { label: '창 열기', run: () => { if (ctx.data.url) window.open(ctx.data.url, '_blank'); ctx.close() } },
        }) },
      ],
    })
  }

  // [기기 연결하기]: 다른 기기가 이 Mac 에 붙을 연결 코드를 만든다 (바로 연결: 앱의 입구 · 중계 서버)
  // 중계 서버 단계 번호: 서버 적기 4 · 서버 설정 5 · 연결 코드 6
  const relayStep = (ctx) => (ctx.v.relay?.state === 'on' ? 6 : ctx.v.relay ? 5 : 4)
  function hostWizard(opts = {}) {
    const { h } = HF
    const choice = (name, desc, now, onclick) => h('button', { type: 'button', onclick }, h('b', {}, name), h('span', {}, desc), h('em', {}, now))
    const warn = () => h('p', { class: 'rwarn' }, '이 코드를 가진 기기는 이 Mac 에 들어올 수 있어요. 메신저로 보냈다면 쓰고 나서 지우고, 필요 없어지면 설정의 기기 목록에서 [거두기] 해요.')
    const moreBtn = (ctx) => h('button', { class: 'btn quiet', type: 'button', onclick: () => { ctx.data.code = null; ctx.data.dname = ''; ctx.draw(true) } }, '다른 기기 하나 더')
    wizard({
      title: '기기 연결하기',
      start: opts.start ?? 0,
      data: opts.data ?? {},
      steps: [
        { label: '방법', view: (ctx) => {
          const v = ctx.v, R = v.relay, rs = relayState(R, v.now), G = v.gate
          return {
            title: '그 기기가 이 Mac 에 어떻게 닿나요?',
            text: '다른 Mac(노트북)의 hudson-fleet 이나 휴대폰에서 이 Mac 의 세션·터미널·작업을 열게 해요. 연결 코드를 만들어 그 기기에 붙여 넣으면 끝이에요.',
            body: [h('div', { class: 'rchoice' },
              choice('같은 망', '같은 와이파이·회사망 안에서 붙어요. 이 앱이 입구를 열어서 원격 로그인도, 공유기 설정도 필요 없어요.',
                G?.state === 'on' ? '지금: 켜짐' : '지금: 꺼짐',
                () => ctx.run(async () => {
                  await remoteOp({ op: 'gate_on' })
                  // 같은 망만: 바깥 길(공유기 포트)은 쓰지 않는다
                  await remoteOp({ op: 'gate_save', upnp: false, wan_host: '', wan_port: 0 })
                  ctx.data.way = 'gate'; ctx.v = await loadRemote()
                  return 3
                })),
              choice('중계 서버 (밖에서도)', '카페·핫스팟·회사 어디서든 붙어요. 밖의 서버(AWS 등)를 거쳐서 공유기는 건드리지 않아요. 휴대폰도 돼요.',
                rs ? `지금: ${rs[1]}` : '지금: 쓰지 않음',
                () => { ctx.data.way = 'relay'; ctx.go(relayStep(ctx)) }))],
          }
        } },
        // (예전) 공유기 포트로 밖에서도: 같은 망·중계 서버 두 가지로 줄여 보이지 않는다
        { label: '밖에서도', skip: () => true, view: (ctx) => ({
          title: '밖에서도 붙게 할까요?',
          text: '집 와이파이에서는 바로 붙어요. 카페·핫스팟에서도 붙으려면 집 공유기가 밖에서 온 연결을 이 Mac 으로 보내 줘야 해요 (포트포워딩). 연결 코드를 가진 기기만 들어오고, 이 앱으로 가는 길만 열려요.',
          body: [h('div', { class: 'rchoice' },
            choice('집 와이파이에서만', '공유기는 그대로 둬요. 나중에 언제든 밖에서도 붙게 바꿀 수 있어요.', '', () => ctx.run(async () => {
              await remoteOp({ op: 'gate_on' })
              const G = ctx.v.gate || {}
              await remoteOp({ op: 'gate_save', upnp: false, wan_host: G.wan_host || '', wan_port: G.wan_port || 0 })
              ctx.data.outside = false; ctx.v = await loadRemote()
              return 3
            })),
            choice('밖에서도', '공유기에 포트를 자동으로 열어 볼게요 (UPnP). 안 되면 공유기 화면에 넣을 값을 알려 드려요.', '', () => ctx.run(async () => {
              await remoteOp({ op: 'gate_on' })
              await remoteOp({ op: 'gate_save', upnp: true, wan_host: ctx.v.gate?.wan_host || '', wan_port: 0 })
              ctx.data.outside = true
              for (let n = 0; n < 24; n++) {
                await new Promise((res) => setTimeout(res, 400))
                ctx.v = await loadRemote()
                if (['ok', 'fail'].includes(ctx.v.gate?.nat?.state)) break
              }
              return 2
            })))],
        }) },
        { label: '공유기', skip: () => true, view: (ctx) => {
          const G = ctx.v.gate || {}, N = G.nat || {}
          if (N.state === 'ok') return {
            title: '공유기에 포트를 열었어요',
            text: '밖에서 온 연결이 이 Mac 의 입구로 와요. 앱이 10분마다 확인해서 공유기를 껐다 켜도 다시 열어요.',
            live: true,
            body: [h('div', { class: 'rbig on' }, h('span', { class: 'rdot on', 'aria-hidden': 'true' }), `바깥 ${N.ext_ip}:${N.ext_port} → 이 Mac ${N.lan_ip}:${G.port}`),
              rField(ctx, 'wh', '바깥 주소 이름 (선택)', { type: 'text', placeholder: 'myhome.iptime.org', spellcheck: 'false', autocomplete: 'off', value: G.wan_host ?? null }, '공유기의 DDNS 이름이 있으면 적어 두세요. 집 주소가 바뀌어도 그대로 붙어요')],
            primary: { label: '다음', run: async () => {
              await remoteOp({ op: 'gate_save', upnp: true, wan_host: ctx.data.wh?.trim() || '', wan_port: 0 })
              ctx.v = await loadRemote()
              return true
            } },
          }
          if (N.cgnat) return {
            title: '이 회선은 밖에서 들어올 수 없어요',
            text: N.error || '공인 주소가 없는 회선이에요.',
            body: [h('p', { class: 'sub' }, '통신사가 여러 집을 주소 하나로 묶는 회선이라 공유기 포트를 열어도 밖에서 닿지 않아요. 밖의 서버를 거치는 중계 서버를 쓰면 돼요. 집 와이파이에서는 지금도 바로 붙어요.')],
            extra: [h('button', { class: 'btn quiet', type: 'button', onclick: () => { ctx.data.outside = false; ctx.go(3) } }, '집 와이파이에서만 쓰기')],
            primary: { label: '중계 서버 쓰기', run: () => { ctx.data.way = 'relay'; return relayStep(ctx) } },
          }
          const lanIp = N.lan_ip || G.lan_ip || '이 Mac 의 IP'
          return {
            title: N.state === 'checking' || !N.state ? '공유기에 포트를 여는 중…' : '공유기에 직접 넣어 주세요',
            text: N.state === 'checking' || !N.state ? '공유기에 물어보는 중이에요.' : (N.error || '공유기가 자동 열기에 답하지 않아요'),
            live: true,
            body: N.state === 'fail' ? [
              h('p', { class: 'sub' }, '공유기 관리 화면의 포트포워딩(NAT·포트 설정)에 아래처럼 하나만 넣으면 돼요.'),
              h('dl', { class: 'rhost' },
                h('dt', {}, '바깥 포트'), h('dd', { class: 'mono' }, String(ctx.data.wp || 443)),
                h('dt', {}, '내부 IP'), h('dd', { class: 'mono' }, lanIp),
                h('dt', {}, '내부 포트'), h('dd', { class: 'mono' }, String(G.port || 8722)),
                h('dt', {}, '방식'), h('dd', { class: 'mono' }, 'TCP')),
              h('p', { class: 'sub' }, '이 Mac 의 내부 IP 가 바뀌지 않게 공유기에서 고정(DHCP 고정 할당)해 두면 좋아요.'),
              h('div', { class: 'rrow2' },
                rField(ctx, 'wh', '바깥 주소 (선택)', { type: 'text', placeholder: '비워 두면 공인 IP 를 찾아 써요', spellcheck: 'false', autocomplete: 'off', value: (G.wan_host_problem ? null : G.wan_host) ?? null }, '공유기의 DDNS 이름(myhome.iptime.org)이 있으면 적어요. 0.0.0.0 이나 192.168.x 는 안쪽 주소라 밖에서 닿지 않아요'),
                rField(ctx, 'wp', '바깥 포트', { type: 'number', min: 1, max: 65535, value: G.wan_port ?? 443 }, '회사·카페에서도 잘 통하는 443 을 권해요'))] : [],
            extra: N.state === 'fail' ? [h('button', { class: 'btn quiet', type: 'button', onclick: () => ctx.run(async () => { await remoteOp({ op: 'gate_save', upnp: true, wan_host: ctx.data.wh?.trim() || '', wan_port: 0 }); await new Promise((res) => setTimeout(res, 2500)); ctx.v = await loadRemote() }) }, '자동으로 다시 열어 보기')] : null,
            primary: N.state === 'fail' ? { label: '넣었어요', run: async () => {
              await remoteOp({ op: 'gate_save', upnp: false, wan_host: ctx.data.wh?.trim() || '', wan_port: Number(ctx.data.wp) || 443 })
              ctx.v = await loadRemote()
              return true
            } } : null,
          }
        } },
        { label: '연결 코드', skip: (ctx) => ctx.data.way !== 'gate', view: (ctx) => {
          const r = ctx.data.code
          if (r) return {
            title: '연결 코드를 그 기기에 붙여 넣어요',
            text: `붙을 Mac 의 hudson-fleet → 설정 → 다른 컴퓨터 → [다른 Mac 더하기] 에 붙여 넣어요. "${ctx.data.made}" 전용 코드예요.`,
            body: [codeBox('연결 코드', r.text),
              h('dl', { class: 'rhost' },
                h('dt', {}, '같은 망'), h('dd', { class: 'mono' }, r.lan || '없음')),
              h('p', { class: 'sub' }, '같은 와이파이·회사망에서 붙어요. 밖에서도 붙으려면 [기기 연결하기] → 중계 서버로 코드를 만들어요.'),
              warn()],
            extra: [moreBtn(ctx)],
            primary: { label: '완료', run: () => { ctx.close() } },
          }
          return {
            title: '연결 코드를 만들어요',
            text: '그 기기 전용 열쇠가 담긴 코드를 만들어요. 기기마다 따로 만들면 나중에 하나씩 끊을 수 있어요.',
            body: [rField(ctx, 'dname', '그 기기 이름', { type: 'text', placeholder: '예: 노트북' })],
            primary: { label: '연결 코드 만들기', busy: '만드는 중…', run: async () => {
              const r = await remoteOp({ op: 'pair_gate', name: ctx.data.dname || '' })
              ctx.data.code = r; ctx.data.made = r.name
              ctx.v = await loadRemote()
            } },
          }
        } },
        { label: '서버', skip: (ctx) => ctx.data.way !== 'relay', view: (ctx) => {
          const r = ctx.v.relay
          return {
            title: '중계 서버를 적어요',
            text: '밖에서 SSH 로 닿는 리눅스 서버(VPS·회사 서버)의 계정이에요. 이 Mac 이 그 서버로 연결을 열어 두고, 다른 기기는 그 서버를 거쳐 들어와요. 원격 로그인은 필요 없어요.',
            body: [rField(ctx, 'rt', '서버 주소', { type: 'text', placeholder: 'user@relay.example.com', spellcheck: 'false', autocomplete: 'off', value: r ? `${r.target}${r.ssh_port ? `:${r.ssh_port}` : ''}` : null }, '포트가 22 가 아니면 :2222 처럼'),
              h('div', { class: 'rrow2' },
                rField(ctx, 'rd', '도메인 (선택)', { type: 'text', placeholder: 'studio.example.com', spellcheck: 'false', autocomplete: 'off', value: r?.domain ?? null }, '휴대폰으로도 열려면. 그 서버의 Caddy 가 https 로 받아요'),
                rField(ctx, 'rp', '중계 포트', { type: 'number', min: 1024, max: 65535, value: r?.relay_port ?? 18770 }, '그 서버 안에서만 열려요'))],
            extra: r ? [h('button', { class: 'btn quiet sm', type: 'button', onclick: async () => {
              if (await HF.ask({ title: '중계 서버를 그만 쓸까요?', body: '연결을 끊고 설정을 지워요. 중계로 연결한 기기는 더 들어오지 못해요. 중계 서버에 넣은 줄은 그 서버에서 지워 주세요.', ok: '그만 쓰기', danger: true })) { await remoteOp({ op: 'relay_clear' }).catch((e) => HF.toast(e.message)); ctx.close() }
            } }, '중계 그만 쓰기')] : null,
            primary: { label: '다음', run: async () => {
              if (!ctx.data.rt?.trim()) throw new Error('서버 주소를 적어 주세요')
              await remoteOp({ op: 'relay_save', target: ctx.data.rt.trim(), relay_port: Number(ctx.data.rp) || 0, domain: ctx.data.rd?.trim() || '' })
              ctx.v = await loadRemote()
              return true
            } },
          }
        } },
        { label: '서버 설정', skip: (ctx) => ctx.data.way !== 'relay', view: (ctx) => {
          const r = ctx.v.relay, L = r?.lines, rs = relayState(r, ctx.v.now)
          return {
            title: '중계 서버에 명령을 한 번 붙여 넣어요',
            text: '중계 서버에 SSH 로 들어가 아래 명령을 그대로 붙여 넣어요. 이 Mac 의 키와, 연결한 기기들이 함께 쓸 키가 들어가요 (둘 다 그 서버의 셸은 못 열고 중계 포트로만).',
            live: true,
            body: !L?.setup ? [h('p', { class: 'sub' }, '먼저 서버를 적어 주세요.')] : [
              codeBox('서버 터미널에 붙여 넣을 명령', L.setup),
              r.on && rs ? h('div', { class: `rbig ${rs[0]}` }, h('span', { class: `rdot${rs[0] === 'on' ? ' on' : rs[0] === 'warn' ? ' warn' : ''}`, 'aria-hidden': 'true' }), `중계 ${rs[1]}`) : null,
              r.on && rs?.[2] ? h('p', { class: 'rerr' }, rs[2]) : null,
              L.caddy ? h('details', { class: 'tmore' }, h('summary', {}, '휴대폰으로도 열려면: Caddy 설정'), codeBox('/etc/caddy/Caddyfile 에 더하고 Caddy 다시 읽기', L.caddy)) : null,
              h('details', { class: 'tmore' }, h('summary', {}, '권장: 끊긴 연결을 빨리 정리'), codeBox('/etc/ssh/sshd_config 에 더하고 sshd 다시 읽기', L.sshd))],
            primary: { label: '붙여 넣었어요', busy: '중계 서버에 붙는 중…', disabled: !L?.setup, run: async () => {
              await remoteOp({ op: 'relay_on' })
              for (let n = 0; n < 30; n++) {
                await new Promise((res) => setTimeout(res, 500))
                ctx.v = await loadRemote()
                const st = ctx.v.relay?.state
                if (st === 'on') return true
                if (st === 'retry') throw new Error(ctx.v.relay.error || '중계 서버에 붙지 못했어요')
              }
              throw new Error('아직 붙지 않았어요. 잠시 뒤 다시 눌러 주세요')
            } },
          }
        } },
        { label: '연결 코드', skip: (ctx) => ctx.data.way !== 'relay', view: (ctx) => {
          const p = ctx.data.code
          if (!p) return {
            title: '연결 코드를 만들어요',
            text: '기기마다 따로 만들면 나중에 하나씩 끊을 수 있어요.',
            body: [ctx.v.relay?.state === 'on' ? null : h('p', { class: 'rerr' }, '중계가 아직 연결되지 않았어요. 코드는 만들 수 있지만 붙으려면 연결돼 있어야 해요.'),
              rField(ctx, 'dname', '그 기기 이름', { type: 'text', placeholder: '예: 노트북 · 휴대폰' })],
            primary: { label: '연결 코드 만들기', run: async () => {
              const r = await remoteOp({ op: 'pair_relay', name: ctx.data.dname || '' })
              ctx.data.code = r; ctx.data.made = r.name
              ctx.v = await loadRemote()
            } },
          }
          const qr = () => { const q = h('div', { class: 'rqrimg', role: 'img', 'aria-label': '휴대폰으로 찍을 QR' }); q.innerHTML = p.qr || ''; return q }
          return {
            title: '연결 코드를 그 기기에 붙여 넣어요',
            text: `노트북: 그 앱의 설정 → 다른 컴퓨터 → [다른 Mac 더하기] 에 붙여 넣어요. "${ctx.data.made}" 전용 코드예요.`,
            body: [codeBox('연결 코드', p.text),
              p.url ? h('div', { class: 'rqr' }, qr(), h('div', {}, h('p', {}, h('b', {}, '휴대폰'), ' — 카메라로 찍어 열어요. 30일 동안 기억해요.'), codeBox('휴대폰용 주소', p.url))) : null,
              warn()],
            extra: [moreBtn(ctx)],
            primary: { label: '완료', run: () => { ctx.close() } },
          }
        } },
      ],
    })
  }

  async function renderRemote(force = false) {
    const { h } = HF
    const box = document.getElementById('settings-remote')
    if (!box) return
    const v = await loadRemote()
    if (!v) {
      if (remoteDenied && HF.changed('settings-remote', remoteDenied)) {
        HF.fill(box, h('div', { class: 'dhead' }, h('h2', { id: 'settings-remote-title' }, '다른 컴퓨터')), h('p', { class: 'mcp-text' }, remoteDenied))
      }
      return
    }
    const sig = JSON.stringify([{ ...v, now: Math.floor(v.now / 60) }, remoteBusy])
    if (!force && (HF.handsOn(box) || !HF.changed('settings-remote', sig)) && box.childElementCount) return
    HF.changed('settings-remote', sig)
    const R = v.relay, rs = relayState(R, v.now), G = v.gate || {}, A = v.awake
    const devices = [...v.allowed.map((a) => ({ name: a.name, via: '직접 SSH', revoke: () => remoteOp({ op: 'disallow', key: a.key }) })),
      ...v.visits.map((x) => ({ name: x.name, via: x.kind === 'gate' ? '같은 망' : '중계 서버', revoke: () => remoteOp({ op: 'visit_revoke', id: x.id }) }))]
    const pill = G.on && G.state === 'retry' ? ['warn', '입구 다시 켜는 중']
      : R?.on && rs[0] !== 'on' ? ['warn', '중계 다시 잇는 중']
      : devices.length && (G.state === 'on' || R?.on || v.remote_login) ? ['on', `기기 ${devices.length} · ${[G.state === 'on' ? '같은 망' : null, R?.on ? '중계' : null].filter(Boolean).join(' · ') || '직접 SSH'}`]
      : ['off', '이 Mac 에 연결한 기기 없음']
    const gateText = G.state === 'on' ? `켜짐 · ${G.routes?.lan || '-'}`
      : G.state === 'starting' ? '켜는 중…' : G.state === 'retry' ? '다시 켜는 중' : '꺼짐'
    const act = async (busyKey, fn) => { remoteBusy = busyKey; renderRemote(true); try { return await fn() } catch (e) { HF.toast(e.message) } finally { remoteBusy = null; renderRemote(true) } }
    const peerRow = (p) => {
      const busy = remoteBusy === `c-${p.id}`
      // 중계: 새 연결 코드(안쪽 SSH 가 그 Mac 에서 끝남)면 종단 간 암호화, 예전 코드면 중계 서버 안에서 평문이라 새 코드를 받아야 함
      const enc = p.via === 'relay' ? (p.e2e ? '종단 간 암호화' : '예전 코드 · 새 연결 코드 필요') : null
      const sub = [VIA[p.via] || '직접 SSH', enc, p.connected ? (ROUTE[p.route] ? `${ROUTE[p.route]} 연결됨` : '연결됨') : null].filter(Boolean).join(' · ')
      return h('li', {},
        h('span', { class: `rdot${p.connected ? ' on' : ''}`, 'aria-hidden': 'true' }),
        h('div', { class: 'rrowt' }, h('b', {}, p.name), h('span', { class: 'sub' }, busy ? '붙는 중…' : sub), p.error && !p.connected && !busy ? h('span', { class: 'rerr' }, p.error) : null),
        h('div', { class: 'racts' },
          !p.via && p.error && !p.connected ? h('button', { class: 'btn quiet sm', type: 'button', onclick: async () => {
            const gate = p.via === 'gate'
            const wan = (p.routes || []).find((x) => x.kind === 'wan')?.addr || ''
            const r = gate
              ? await HF.ask({ title: '바깥 주소 적기', body: '밖에서 붙을 주소예요. 그 Mac 의 공유기 DDNS 이름(또는 외부 IP)과 포트를 적어요. 붙으면 그 Mac 이 알려 주는 주소로 저절로 고쳐져요.', ok: '적기', fields: [{ label: '바깥 주소', value: wan, placeholder: 'myhome.iptime.org:443' }] })
              : await HF.ask({ title: '붙을 주소 바꾸기', body: '밖에서 붙으면 같은 네트워크 이름(.local)이 안 닿아요. 공유기·VPN 주소로 바꿔요.', ok: '바꾸기', fields: [{ label: 'SSH 주소', value: p.addr, placeholder: 'user@주소:포트' }] })
            if (r?.[0]?.trim()) act('u', () => remoteOp({ op: 'update', id: p.id, target: r[0].trim() }))
          } }, p.via === 'gate' ? '바깥 주소 적기' : '주소 바꾸기') : null,
          h('button', { class: 'btn sm', type: 'button', disabled: !!remoteBusy, onclick: () => act(`c-${p.id}`, async () => { const r = await remoteOp({ op: 'connect', id: p.id }); if (r?.url) window.open(r.url, '_blank') }) }, p.connected ? '창 열기' : '열기'),
          p.connected ? h('button', { class: 'btn quiet sm', type: 'button', onclick: () => act('d', () => remoteOp({ op: 'disconnect', id: p.id })) }, '끊기') : null,
          h('button', { class: 'btn quiet sm', type: 'button', disabled: !!remoteBusy, 'aria-label': `${p.name} 빼기`, onclick: async () => {
            if (await HF.ask({ title: `${p.name} 을 목록에서 뺄까요?`, body: '붙어 있으면 끊고, 이 기기에 둔 연결 코드의 키도 지워요.', ok: '빼기', danger: true })) act('r', () => remoteOp({ op: 'remove', id: p.id }))
          } }, '빼기')))
    }
    const deviceRow = (d) => h('li', {},
      h('div', { class: 'rrowt' }, h('b', {}, d.name), h('span', { class: 'sub' }, d.via)),
      h('div', { class: 'racts' }, h('button', { class: 'btn quiet sm', type: 'button', disabled: !!remoteBusy, 'aria-label': `${d.name} 거두기`, onclick: async () => {
        if (await HF.ask({ title: `${d.name} 의 연결을 거둘까요?`, body: '그 기기는 이제 이 Mac 에 들어오지 못해요. 다시 붙으려면 연결 코드를 새로 만들어요.', ok: '거두기', danger: true })) act('x', d.revoke)
      } }, '거두기')))
    HF.fill(box,
      h('div', { class: 'dhead' }, h('h2', { id: 'settings-remote-title' }, '다른 컴퓨터'), h('span', { class: `pill mcp-${pill[0]}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), pill[1])),
      h('p', { class: 'mcp-text' }, '다른 Mac 의 hudson-fleet 을 이 앱 창으로 열거나, 다른 기기가 이 Mac 을 열게 해요. 잇는 일은 연결 코드 하나로 해요.'),
      h('div', { class: 'rsec' },
        h('h3', {}, '붙는 컴퓨터'),
        v.peers.length ? h('ul', { class: 'rpeers' }, v.peers.map(peerRow)) : h('p', { class: 'sub' }, '아직 없어요. 그 Mac 에서 만든 연결 코드로 더해요.'),
        h('div', { class: 'acts' }, h('button', { class: 'btn', type: 'button', onclick: () => addPeerWizard() }, '다른 Mac 더하기'))),
      h('div', { class: 'rsec' },
        h('h3', {}, '이 Mac 에 연결한 기기'),
        devices.length ? h('ul', { class: 'rpeers' }, devices.map(deviceRow)) : h('p', { class: 'sub' }, '아직 없어요.'),
        h('dl', { class: 'rhost' },
          h('dt', {}, '같은 망'), h('dd', { class: `rst ${G.state === 'on' ? 'on' : G.state === 'retry' ? 'warn' : 'off'}` }, gateText),
          v.allowed.length ? h('dt', {}, '원격 로그인') : null, v.allowed.length ? h('dd', {}, v.remote_login ? '켜짐 (직접 SSH 로 들어올 수 있음)' : '꺼짐') : null,
          h('dt', {}, '중계 서버'), h('dd', { class: rs ? `rst ${rs[0]}` : '' }, R ? `${R.on ? rs[1] : '꺼짐'} · ${R.target.split('@').pop()}${R.domain ? ` · ${R.domain}` : ''}` : '쓰지 않음'),
          R ? h('dt', {}, '중계 암호화') : null, R ? h('dd', {}, R.e2e_only ? '종단 간 암호화만 받음 (중계 서버는 내용을 못 봐요)' : '노트북 앱은 종단 간 암호화 · 휴대폰·브라우저 주소는 중계 서버에서 https 가 끝나요') : null,
          // 원격을 켜 둔 동안 이 Mac 이 잠들면 밖에서 붙을 수 없다
          A ? h('dt', {}, '잠자기 막기') : null,
          A ? h('dd', { class: `rst ${A.held ? 'on' : 'off'}` }, !A.on ? '꺼짐 · 원격을 켜 둬도 이 Mac 이 잠들 수 있어요' : A.held ? '막는 중 · 원격을 켜 둔 동안 이 Mac 이 잠들지 않아요 (화면은 꺼져요)' : '켜짐 · 중계나 같은 망을 켜면 이 Mac 이 잠들지 않게 해요') : null),
        R?.on && R.state === 'retry' && R.error ? h('p', { class: 'rerr' }, R.error) : null,
        G.on && G.state === 'retry' && G.error ? h('p', { class: 'rerr' }, G.error) : null,
        h('div', { class: 'acts' },
          h('button', { class: 'btn ghost', type: 'button', onclick: () => hostWizard() }, '기기 연결하기'),
          G.on ? h('button', { class: 'btn quiet', type: 'button', onclick: async () => {
            if (await HF.ask({ title: '같은 망 입구를 끌까요?', body: '이 Mac 의 입구를 닫아요. 같은 망으로 붙은 기기는 들어오지 못해요 (기기 목록은 그대로라 다시 켜면 이어져요).', ok: '끄기', danger: true })) act('goff', () => remoteOp({ op: 'gate_off' }))
          } }, '같은 망 끄기') : null,
          !G.on && v.visits.some((x) => x.kind === 'gate') ? h('button', { class: 'btn quiet', type: 'button', onclick: () => act('gon', () => remoteOp({ op: 'gate_on' })) }, '같은 망 켜기') : null,
          R && !R.on ? h('button', { class: 'btn quiet', type: 'button', onclick: () => act('on', () => remoteOp({ op: 'relay_on' })) }, '중계 켜기') : null,
          R?.on ? h('button', { class: 'btn quiet', type: 'button', onclick: () => act('off', () => remoteOp({ op: 'relay_off' })) }, '중계 끄기') : null,
          A ? h('button', { class: 'btn quiet', type: 'button', onclick: () => act('aw', () => remoteOp({ op: A.on ? 'awake_off' : 'awake_on' })) }, A.on ? '잠자기 막기 끄기' : '잠자기 막기 켜기') : null)),
      h('details', { class: 'tmore' }, h('summary', {}, '무엇을 하나요'),
        h('ul', {},
          h('li', {}, '이 Mac 에서 [기기 연결하기] 로 연결 코드를 만들어 그 기기의 [다른 Mac 더하기] 에 붙여 넣으면 이어져요. [열기] 하면 그 Mac 의 hudson-fleet 화면을 새 창으로 열어요 (세션·터미널·작업 그대로).'),
          h('li', {}, '같은 망: 같은 와이파이·회사망 안에서 이 앱이 직접 여는 입구(포트 ' + (G.port || 8722) + ')로 붙어요. 원격 로그인도 공유기 설정도 필요 없어요. 연결 코드에는 그 기기 전용 열쇠와 입구 지문이 담기고, 그 열쇠로는 셸이 열리지 않고 이 앱으로 가는 터널만 돼요.'),
          h('li', {}, '중계 서버: 밖(카페·핫스팟·회사)에서도. 이 Mac 이 밖의 서버(AWS 등)로 나가는 연결을 열어 두고, 다른 기기는 그 서버를 거쳐 들어와요. 공유기를 건드리지 않고, 휴대폰도 돼요.'),
          h('li', {}, '중계의 종단 간 암호화: 노트북 앱은 중계 서버를 지나 이 Mac 의 입구까지 SSH 를 하나 더 이어요. 그 SSH 는 이 Mac 에서 끝나고 연결 코드에 담긴 이 Mac 의 열쇠만 믿어서, 중계 서버는 오가는 내용을 볼 수도 가로챌 수도 없어요. 예전 연결 코드로 더한 기기는 새 코드를 받아야 해요.'),
          h('li', {}, '잠자기 막기: 중계나 같은 망을 켜 둔 동안 이 Mac 이 저절로 잠들지 않게 해요 (화면은 꺼지고, 덮개를 닫으면 잠들어요). 잠들면 밖에서 붙을 수 없어요.'),
          h('li', {}, '붙는 쪽이 잠들었다 깨거나 와이파이·테더링이 바뀌면 그 Mac 으로 가는 길을 바로 새로 이어요. 열어 둔 터미널도 저절로 다시 붙어요.'),
          h('li', {}, '연결 코드는 그 Mac 에 들어오는 열쇠예요. 기기 목록에서 [거두기] 하면 그 기기만 끊겨요.'))))
  }
  // 설정 → 터미널로 옮기기: [터미널로 옮기기] 로 열 밖의 터미널 앱 (이 창에 기억)
  function renderOutTerm() {
    const { h } = HF
    const box = document.getElementById('settings-out')
    if (!box) return
    if (!termApps) { loadTermApps().then(() => renderOutTerm()); return }
    const cur = termApps.some((a) => a.id === outTermApp()) ? outTermApp() : 'default'
    if (!HF.changed('settings-out', JSON.stringify([termApps, cur])) && box.childElementCount) return
    HF.fill(box,
      h('h2', { id: 'settings-out-title' }, '터미널로 옮기기'),
      h('p', { class: 'sub' }, '앱 터미널 세션의 [터미널로 옮기기] 를 누르면 앱 터미널을 닫고 같은 세션을 이 앱에서 이어 열어요. 네이티브 터미널이라 더 가벼워요. 옮긴 세션도 앱의 세션 목록·대화·작업 기록에서 계속 보여요.'),
      h('dl', { class: 'meta' },
        h('div', {}, h('dt', {}, h('label', { for: 'out-term' }, '열 앱')), h('dd', {},
          h('select', { id: 'out-term', class: 'tlsel', onchange: (e) => { try { localStorage.setItem('hfoutterm', e.target.value) } catch { /* 이번만 */ } renderOutTerm() } },
            termApps.map((a) => h('option', { value: a.id, selected: a.id === cur || null }, a.name)))))),
      h('p', { class: 'sub' }, cur === 'ghostty'
        ? 'Mac 의 Ghostty 는 명령으로 기존 창에 새 창을 열 수 없어, 옮길 때마다 Ghostty 를 하나씩 새로 띄워요.'
        : '기본 터미널은 .command 파일을 여는 앱이에요 (보통 Terminal). Finder 에서 .command 파일의 [다음으로 열기]를 바꾸면 그 앱으로 열려요.'))
  }

  function renderDirs() {
    const { h } = HF
    const box = document.getElementById('settings-dirs')
    if (!box || !dirs || !HF.changed('settings-dirs', JSON.stringify(dirs))) return
    box.replaceChildren(
      h('h2', { id: 'settings-dirs-title' }, '폴더'),
      h('dl', { class: 'meta' },
        h('div', {}, h('dt', {}, 'Job·워크플로우 저장 위치'), h('dd', { class: 'mono' }, tilde(dirs.jobs_dir, dirs.home))),
        h('div', {}, h('dt', {}, '기록·결과물·설정 저장 위치'), h('dd', { class: 'mono' }, tilde(dirs.data_dir, dirs.home))),
        h('div', {}, h('dt', {}, '버전'), h('dd', { class: 'mono' }, dirs.version))))
  }

  // [도우미 알림]: Claude Code 훅(UserPromptSubmit)으로 사람이 말을 보낼 때마다, 그 세션에 연결된 도우미를 Claude 에게 알린다.
  // 켜고 끄는 것은 Claude Code 사용자 설정(~/.claude/settings.json)의 한 줄이라 사람이 버튼으로 정한다
  let hook = null
  let hookBusy = false
  const HOOK_STATE = {
    on: ['on', '켜짐', '사람이 말을 보낼 때마다, 그 세션에 연결된 도우미가 있으면 Claude 에게 알려요. 방금 연결한 도우미도 다음 말부터 바로 써요.'],
    elsewhere: ['warn', '다른 곳을 가리킴', '다른 위치의 이 앱이 훅으로 등록돼 있어요. 앱을 옮겼거나 개발용으로 넣은 것일 수 있어요. [다시 켜기]를 누르면 이 앱으로 바꿔요.'],
    off: ['off', '꺼짐', '켜면 사람이 말을 보낼 때마다, 그 세션에 도우미가 연결돼 있을 때만 "연결된 도우미: 그림 그리기 → Codex" 같은 한 줄을 Claude 에게 덧붙여요. 꺼져 있어도 세션이 시작될 때는 작업 기록 도구가 알려요.'],
  }
  async function loadHook() { try { hook = await HF.api('/api/hook') } catch { /* 그대로 */ } }
  async function hookAction(action) {
    const file = hook?.file ? tilde(hook.file, dirs?.home) : '~/.claude/settings.json'
    const yes = await HF.ask(action === 'off'
      ? { title: '도우미 알림을 끌까요?', body: `Claude Code 사용자 설정(${file})에서 이 앱의 훅 한 줄만 빼요. 다른 설정은 그대로예요.`, ok: '끄기', danger: true }
      : { title: 'Claude Code 에 도우미 알림 훅을 넣을까요?', body: `Claude Code 사용자 설정(${file})의 hooks.UserPromptSubmit 에 한 줄을 더해요. 다른 설정은 글자 그대로 두고, 바꾸기 전 설정은 앱 기록 폴더에 복사해 둬요.\n넣을 명령: ${hook?.command || '(이 앱) hook prompt'}`, ok: hook?.state === 'elsewhere' ? '다시 켜기' : '켜기' })
    if (!yes) return
    hookBusy = true
    renderHook()
    try {
      hook = await HF.api('/api/hook', { action })
      HF.toast(action === 'on' ? '도우미 알림을 켰어요. 열려 있는 세션도 다음 말부터 알려요.' : '도우미 알림을 껐어요')
    } catch (e) { HF.toast(e.message); await loadHook() }
    hookBusy = false
    renderHook()
  }
  function renderHook() {
    const box = document.getElementById('settings-hook')
    if (!box) return
    const { h } = HF
    if (!hook) { box.replaceChildren(h('h2', { id: 'settings-hook-title' }, '도우미 알림'), h('p', { class: 'sub' }, '확인 중…')); return }
    if (!HF.changed('settings-hook', JSON.stringify([hook, hookBusy]))) return
    const [tone, label, text] = HOOK_STATE[hook.state] || ['off', hook.state, '']
    const btn = (action, name, cls) => h('button', { class: cls, type: 'button', disabled: hookBusy, onclick: () => hookAction(action) }, hookBusy ? '처리 중…' : name)
    const acts = hook.state === 'on' ? [btn('off', '끄기', 'btn ghost')] : hook.state === 'elsewhere' ? [btn('on', '다시 켜기', 'btn'), btn('off', '끄기', 'btn ghost')] : [btn('on', '켜기', 'btn')]
    box.replaceChildren(
      h('div', { class: 'dhead' }, h('h2', { id: 'settings-hook-title' }, '도우미 알림 (Claude Code 훅)'), h('span', { class: `pill mcp-${tone}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), label)),
      h('p', { class: 'mcp-text' }, text),
      h('dl', { class: 'meta' },
        h('div', {}, h('dt', {}, '이 앱의 명령'), h('dd', { class: 'mono' }, hook.command)),
        hook.current && hook.current !== hook.command ? h('div', {}, h('dt', {}, '지금 등록된 명령'), h('dd', { class: 'mono' }, hook.current)) : null,
        h('div', {}, h('dt', {}, '설정 파일'), h('dd', { class: 'mono' }, tilde(hook.file, dirs?.home)))),
      h('div', { class: 'acts' }, acts),
      h('details', { class: 'tmore' }, h('summary', {}, '무엇을 하나요'),
        h('ul', {},
          h('li', {}, '켜기: Claude Code 사용자 설정의 hooks.UserPromptSubmit 에 "(이 앱) hook prompt" 를 더해요. 같은 것이 있으면 바꿔요.'),
          h('li', {}, '사람이 말을 보낼 때마다 Claude Code 가 이 명령을 불러, 그 세션에 연결된 도우미가 있으면 한 줄을 Claude 에게 덧붙여요. 도우미가 없거나 앱이 꺼져 있으면 아무것도 덧붙이지 않아요.'),
          h('li', {}, '세션이 시작될 때는 켜지 않아도 작업 기록 도구가 그 세션의 도우미를 알려요. 이 훅은 그 뒤에 연결한 도우미까지 바로 알게 해요.'),
          h('li', {}, '끄기: 이 앱의 한 줄만 빼요. 바꾸기 전 설정은 앱 기록 폴더의 claude-settings.before-hook.json 에 남아요.'))))
  }

  // 기록 보관: Job·워크플로우 실행의 진행 기록과 결과물 사본을 얼마나 둘지 (처음에는 지우지 않음)
  let keepSet = null
  let keepBusy = false
  const KEEP_LABEL = { 0: '지우지 않음 (모두 보관)', 7: '7일', 30: '30일', 90: '90일', 180: '180일', 365: '1년' }
  async function loadKeep() { try { keepSet = await HF.api('/api/settings') } catch { /* 그대로 */ } }
  async function changeKeep(days, sel) {
    const back = () => { sel.value = String(keepSet.retention_days) }
    if (days === keepSet.retention_days) return
    if (days > 0) {
      let pv
      try { pv = await HF.api(`/api/retention/preview?days=${days}`) } catch (e) { HF.toast(e.message); back(); return }
      if (pv.runs > 0) {
        const yes = await HF.ask({
          title: `${KEEP_LABEL[days]}보다 오래된 기록을 지울까요?`,
          body: `지금 기준으로 실행 ${pv.runs}개의 진행 기록과 결과물 사본(${HF.bytes(pv.bytes)})이 바로 지워져요. 되돌릴 수 없어요.\n실행 목록의 줄(언제·결과 한 줄·비용)은 남고, 그 뒤로는 한 시간마다 정리해요.`,
          ok: '바꾸고 지우기',
          danger: true,
        })
        if (!yes) { back(); return }
      }
    }
    keepBusy = true
    renderKeep()
    try {
      keepSet = await HF.api('/api/settings', { retention_days: days })
      const p = keepSet.pruned
      HF.toast(p ? `실행 ${p.runs}개의 기록(${HF.bytes(p.bytes)})을 지웠어요` : days ? `기록을 ${KEEP_LABEL[days]} 보관하게 바꿨어요` : '기록을 지우지 않게 바꿨어요')
    } catch (e) { HF.toast(e.message); await loadKeep() }
    keepBusy = false
    renderKeep()
  }
  function renderKeep() {
    const { h } = HF
    const box = document.getElementById('settings-keep')
    if (!box) return
    if (!keepSet) { box.replaceChildren(h('h2', { id: 'settings-keep-title' }, '기록 보관'), h('p', { class: 'sub' }, '확인 중…')); return }
    if (!HF.changed('settings-keep', JSON.stringify([keepSet, keepBusy]))) return
    const sel = h('select', { id: 'keep-days', 'aria-label': '보관 기간', disabled: keepBusy, onchange: (e) => changeKeep(Number(e.target.value), e.target) },
      keepSet.choices.map((d) => h('option', { value: String(d), selected: d === keepSet.retention_days }, KEEP_LABEL[d] || `${d}일`)))
    const last = keepSet.last
    HF.fill(box,
      h('h2', { id: 'settings-keep-title' }, '기록 보관'),
      h('p', { class: 'sub' }, 'Job·워크플로우 실행의 진행 기록과 결과물 사본을 얼마나 둘지 정해요. 기간이 지나면 지우고, 실행 목록의 줄(언제·결과 한 줄·비용)은 남아요. 작업 기록(Tasks)과 Claude Code·Codex 의 대화 기록은 지우지 않아요.'),
      h('dl', { class: 'meta' },
        h('div', {}, h('dt', {}, h('label', { for: 'keep-days' }, '보관 기간')), h('dd', {}, sel)),
        h('div', {}, h('dt', {}, '지금 쌓인 양'), h('dd', {}, HF.bytes(keepSet.usage_bytes))),
        last ? h('div', {}, h('dt', {}, '마지막 정리'), h('dd', {}, `${HF.when(last.at)} · 실행 ${last.runs}개 · ${HF.bytes(last.bytes)}`)) : null),
      keepSet.retention_days ? null : h('p', { class: 'sub' }, '지금은 지우지 않아요. 예약을 자주 돌리면 기록이 계속 쌓이니 기간을 정해 두는 게 좋아요.'))
  }

  const settings = {
    async tick() {
      renderSettings()
      renderTermLook()
      renderOutTerm()
      renderRemote()
      renderUpdate()
      if (!dirs) { try { dirs = await HF.api('/api/status') } catch { /* 그대로 */ } }
      renderDirs()
      if (!keepBusy) await loadKeep()
      renderKeep()
      // MCP 확인은 느릴 수 있어 기다리지 않고, 답이 오면 그린다
      loadMcp(false).then(renderSettings)
      await loadHook()
      renderHook()
    },
  }

  // ── ⌘K 찾기: 세션 이름·폴더로 바로 가고, 끝난 세션까지 대화 내용으로 찾는다 ──
  // 어디서든 ⌘K (터미널 안에서도: Mac 터미널 프로그램은 ⌘ 키를 받지 않는다). Ctrl+K 는 셸의 줄 지우기라 쓰지 않는다
  const FIND_PAGES = [['현황', '#live'], ['Tasks', '#tasks'], ['Sessions', '#sessions'], ['Workflows', '#flows'], ['Projects', '#para'], ['설정', '#settings']]
  const pad2f = (n) => String(n).padStart(2, '0')
  const whenIso = (iso) => { const d = new Date(iso); return Number.isNaN(d.getTime()) ? '' : `${d.getMonth() + 1}/${d.getDate()} ${pad2f(d.getHours())}:${pad2f(d.getMinutes())}` }
  // 찾은 낱말을 <mark> 로 (글은 글자로만 넣는다)
  function marked(text, q) {
    const out = []
    const low = text.toLowerCase()
    const n = q.toLowerCase()
    let i = 0
    while (n && i < text.length) {
      const j = low.indexOf(n, i)
      if (j < 0) break
      if (j > i) out.push(text.slice(i, j))
      out.push(HF.h('mark', {}, text.slice(j, j + n.length)))
      i = j + n.length
    }
    out.push(text.slice(i))
    return out
  }
  let fdlg = null
  function openFinder() {
    const { h } = HF
    if (fdlg?.open) { fdlg.querySelector('input').select(); return }
    if (!fdlg) {
      fdlg = h('dialog', { class: 'kfind', 'aria-label': '찾기' })
      document.body.append(fdlg)
    }
    const input = h('input', { type: 'search', class: 'kq', placeholder: '세션 이름·폴더, 대화 내용 (두 글자부터)', 'aria-label': '세션·대화 찾기', autocomplete: 'off', spellcheck: 'false' })
    const listEl = h('div', { class: 'klist', role: 'listbox', 'aria-label': '찾은 것' })
    fdlg.replaceChildren(input, listEl, h('div', { class: 'kfoot' }, '↑↓ 고르기 · Enter 열기 · Esc 닫기 · 끝난 세션까지 대화 내용으로 찾아요'))
    let rows = []
    let active = 0
    let seq = 0
    let found = null
    let timer = null
    const go = (href) => { fdlg.close(); HF.go(href) }
    const setActive = (i) => {
      active = Math.max(0, Math.min(i, rows.length - 1))
      rows.forEach((r, k) => { r.el.classList.toggle('on', k === active); r.el.setAttribute('aria-selected', String(k === active)) })
      rows[active]?.el.scrollIntoView({ block: 'nearest' })
    }
    const draw = () => {
      const q = input.value.trim()
      const words = q.toLowerCase().split(/\s+/).filter(Boolean)
      const sess = (sst.list || []).filter((x) => words.every((w) => `${x.title || ''} ${x.name || ''} ${x.cwd || ''}`.toLowerCase().includes(w)))
      const pages = FIND_PAGES.filter(([n]) => !q || n.toLowerCase().includes(q.toLowerCase()))
      rows = []
      const out = []
      const row = (el, href) => {
        const i = rows.length
        rows.push({ el, href })
        el.addEventListener('mousemove', () => { if (active !== i) setActive(i) })
        el.addEventListener('click', () => go(href))
        return el
      }
      const group = (label, items) => { if (items.length) out.push(h('div', { class: 'kgroup' }, label), ...items) }
      group('세션', sess.slice(0, 8).map((x) => row(h('div', { class: 'krow', role: 'option' },
        h('div', { class: 'khead' },
          h('span', { class: `sdot g-${gOf(x)}`, 'aria-hidden': 'true' }),
          h('span', { class: 'kt' }, ...marked(short(x.title || x.name || x.sid.slice(0, 8), 70), words[0] || '')),
          x.live ? agentTag(x) : h('span', { class: 'kday' }, day(x.last) || '끝남')),
        x.cwd ? h('div', { class: 'ksub' }, tilde(x.cwd, st.graph?.home)) : null), `#session-${x.sid}`)))
      // 이동: 찾는 글이 화면 이름과 맞으면 대화 내용보다 먼저 (예: "설정" + Enter 는 설정 화면으로)
      const pageGroup = () => group('이동', pages.map(([n, href]) => row(h('div', { class: 'krow', role: 'option' }, h('div', { class: 'khead' }, h('span', { class: 'kt' }, n))), href)))
      if (q) pageGroup()
      if (q.length >= 2) {
        const ready = found?.q === q
        const hits = ready ? found.results : []
        group(ready ? `대화 내용 ${hits.length}${found.complete ? '' : '+'}` : '대화 내용 찾는 중…', hits.map((r) => row(h('div', { class: 'krow', role: 'option' },
          h('div', { class: 'khead' },
            h('span', { class: `sdot g-${r.live ? 'idle' : 'closed'}`, 'aria-hidden': 'true' }),
            h('span', { class: 'kt' }, short(r.title || r.sid.slice(0, 8), 60)),
            h('span', { class: 'kday' }, `${r.role === 'user' ? '내 말' : '답'} · ${whenIso(r.at)}`)),
          h('div', { class: 'ksnip' }, ...marked(r.snippet || '', q))), `#session-${r.sid}`)))
        if (!ready) out.push(h('p', { class: 'knone' }, '찾는 중…'))
        else if (!hits.length) out.push(h('p', { class: 'knone' }, '대화 내용에서 찾지 못했어요'))
      }
      if (!q) pageGroup()
      listEl.replaceChildren(...out)
      setActive(active)
    }
    input.addEventListener('input', () => {
      active = 0
      draw()
      clearTimeout(timer)
      const q = input.value.trim()
      if (q.length < 2) return
      timer = setTimeout(async () => {
        const my = ++seq
        try {
          const r = await HF.api(`/api/search?q=${encodeURIComponent(q)}`, null, { timeout: 15000 })
          if (my !== seq || !fdlg.open) return
          found = { q, results: r.results || [], complete: r.complete !== false }
          draw()
        } catch { /* 다음 글자에 다시 */ }
      }, 220)
    })
    input.addEventListener('keydown', (e) => {
      if (e.isComposing || e.keyCode === 229) return
      if (e.key === 'ArrowDown') { e.preventDefault(); setActive(active + 1) }
      else if (e.key === 'ArrowUp') { e.preventDefault(); setActive(active - 1) }
      else if (e.key === 'Enter') { e.preventDefault(); if (rows[active]) go(rows[active].href) }
      // 찾기 칸(type=search)은 글자가 있으면 첫 Esc 가 칸만 비운다: 한 번에 닫는다
      else if (e.key === 'Escape') { e.preventDefault(); fdlg.close() }
    })
    draw()
    fdlg.showModal()
    input.focus()
    // 세션 목록이 오래됐을 수 있어 새로 읽는다 (다른 화면에 있었으면 비어 있다)
    HF.api('/api/sessions').then((list) => { sst.list = list; if (fdlg.open) draw() }).catch(() => {})
  }
  document.addEventListener('keydown', (e) => {
    const k = e.key === 'k' || e.key === 'K'
    if (k && !e.altKey && ((e.metaKey && !e.ctrlKey && !e.shiftKey) || (e.ctrlKey && e.shiftKey && !e.metaKey))) {
      e.preventDefault()
      e.stopPropagation()
      openFinder()
    }
  }, true)

  // ── 확장 (#extensions): Claude Code · Codex · Antigravity 마다 들인 플러그인 · 스킬 · MCP 서버 ──
  const AGENT_TABS = [['claude', 'Claude Code'], ['codex', 'Codex'], ['agy', 'Antigravity']]
  const ext = { data: null, at: 0, tab: store.get('exttab', 'claude'), busy: false }
  async function extLoad(fresh) {
    if (ext.busy) return
    ext.busy = true
    if (fresh || !ext.data) renderExt()
    try { ext.data = await HF.api(`/api/extensions${fresh ? '?fresh=1' : ''}`, null, { timeout: 120000 }); ext.at = Date.now() } catch (e) { HF.toast(e.message) }
    ext.busy = false
    renderExt()
  }
  function renderExt() {
    const { h } = HF
    const tabs = $('ext-tabs'), body = $('ext-body')
    if (!tabs || !body) return
    if (!$('ext-reload').dataset.on) { $('ext-reload').dataset.on = '1'; $('ext-reload').addEventListener('click', () => extLoad(true)) }
    const d = ext.data
    const n = (a) => d?.[a]?.ok ? (d[a].plugins.length + d[a].skills.length + d[a].mcp.length) : 0
    tabs.replaceChildren(...AGENT_TABS.map(([k, name]) => h('button', { type: 'button', role: 'tab', class: `ext-tab ag-${k}`, 'aria-selected': String(ext.tab === k), onclick: () => { ext.tab = k; store.set('exttab', k); renderExt() } },
      h('span', { class: 'ext-dot', 'aria-hidden': 'true' }), name, d ? h('span', { class: 'bcount' }, String(n(k))) : null)))
    if (!d) { body.replaceChildren(h('p', { class: 'sub' }, ext.busy ? '에이전트마다 목록을 모으는 중… (몇 초 걸려요)' : '불러오지 못했어요. [새로 읽기] 를 눌러 주세요.')); return }
    const sum = $('ext-sum')
    if (sum) sum.textContent = AGENT_TABS.map(([k, name]) => d[k]?.ok ? `${name} ${d[k].plugins.length}·${d[k].skills.length}·${d[k].mcp.length}` : `${name} 없음`).join('  ·  ') + '  (플러그인·스킬·MCP)'
    const a = d[ext.tab]
    if (!a?.ok) { body.replaceChildren(h('div', { class: 'card ext-card' }, h('p', { class: 'sub' }, a?.note || '없어요'))); return }
    const act = async (op, x, ask) => {
      if (ask && !(await HF.ask(ask))) return
      try { await HF.api('/api/extensions/action', { agent: ext.tab, op, id: x.id, path: x.path }); if (op !== 'reveal') { HF.toast('바꿨어요'); await extLoad(true) } } catch (e) { HF.toast(e.message) }
    }
    const chip = (t) => t ? h('span', { class: 'ttag' }, t) : null
    const plugins = h('section', { class: 'card ext-card' },
      h('h2', {}, '플러그인', h('span', { class: 'bcount' }, String(a.plugins.length))),
      a.plugins.length ? h('div', { class: 'ext-list' }, a.plugins.map((x) => h('div', { class: 'ext-row' },
        h('span', { class: `pill ${x.enabled ? 'ext-on' : 'ext-off'}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), x.enabled ? '켜짐' : '꺼짐'),
        h('div', { class: 'ext-main' }, h('b', {}, x.name), x.summary ? h('span', { class: 'sub' }, x.summary) : null),
        chip(x.source), x.version ? h('span', { class: 'sub mono' }, `v${x.version}`) : null,
        h('span', { class: 'ext-acts' },
          ext.tab === 'claude' ? h('button', { class: 'btn ghost sm', type: 'button', onclick: () => act(x.enabled ? 'disable' : 'enable', x) }, x.enabled ? '끄기' : '켜기') : null,
          ext.tab === 'claude' || ext.tab === 'codex' ? h('button', { class: 'btn ghost sm danger-text', type: 'button', onclick: () => act(ext.tab === 'codex' ? 'remove' : 'uninstall', x, { title: '플러그인을 지울까요?', body: `"${x.name}" 플러그인을 이 Mac 의 ${ext.tab === 'codex' ? 'Codex' : 'Claude Code'} 에서 지워요. 다시 쓰려면 다시 깔아야 해요.`, ok: '지우기', danger: true }) }, '지우기') : null))))
        : h('p', { class: 'sub' }, '들인 플러그인이 없어요.'))
    const skills = h('section', { class: 'card ext-card' },
      h('h2', {}, '스킬', h('span', { class: 'bcount' }, String(a.skills.length))),
      a.skills.length ? h('div', { class: 'ext-list' }, a.skills.map((x) => h('div', { class: 'ext-row' },
        h('div', { class: 'ext-main' }, h('b', {}, x.name), x.desc ? h('span', { class: 'sub ext-desc', title: x.desc }, x.desc) : null),
        chip(x.source),
        h('span', { class: 'ext-acts' },
          h('button', { class: 'btn ghost sm', type: 'button', onclick: () => showSkill(x) }, '보기'),
          h('button', { class: 'btn ghost sm', type: 'button', title: 'Finder 에서 이 스킬 폴더 보기', onclick: () => act('reveal', { path: x.folder }) }, 'Finder')))))
        : h('p', { class: 'sub' }, '들인 스킬이 없어요.'))
    const mcp = h('section', { class: 'card ext-card' },
      h('h2', {}, 'MCP 서버', h('span', { class: 'bcount' }, String(a.mcp.length))),
      a.mcp.length ? h('div', { class: 'ext-list' }, a.mcp.map((x) => h('div', { class: 'ext-row' },
        h('span', { class: `pill ${x.ok ? 'ext-on' : 'ext-warn'}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), x.ok ? '연결됨' : (x.status || '확인 필요')),
        h('div', { class: 'ext-main' }, h('b', {}, x.name), h('span', { class: 'sub mono ext-desc', title: x.target }, x.target)))))
        : h('p', { class: 'sub' }, '등록한 MCP 서버가 없어요.'))
    body.replaceChildren(plugins, skills, mcp,
      a.errors?.length ? h('p', { class: 'error' }, `일부를 읽지 못했어요: ${a.errors.join(' · ')}`) : null,
      h('p', { class: 'sub ext-foot' }, `처음부터 들어 있는 플러그인·스킬(Claude Code 기본, Anthropic 기본 스킬, Codex 기본)은 빼고 보여요. ${ext.at ? `${new Date(ext.at).toLocaleTimeString()} 에 읽음` : ''}`))
  }
  async function showSkill(x) {
    const { h } = HF
    let text = ''
    try { text = (await HF.api(`/api/extensions/skill?path=${encodeURIComponent(x.path)}`)).text } catch (e) { HF.toast(e.message); return }
    let dlg = $('skill-dlg')
    if (!dlg) { dlg = h('dialog', { id: 'skill-dlg', class: 'ask wide', 'aria-labelledby': 'skill-title' }); document.body.append(dlg) }
    dlg.replaceChildren(h('div', { class: 'ask-form' },
      h('h2', { id: 'skill-title' }, x.name),
      h('p', { class: 'sub mono' }, x.path),
      h('pre', { class: 'skillpre' }, text),
      h('div', { class: 'ask-acts' }, h('button', { class: 'btn', type: 'button', onclick: () => dlg.close() }, '닫기'))))
    if (!dlg.open) dlg.showModal()
  }
  const extensions = {
    async tick() { if (!ext.data && !ext.busy) return extLoad(false); if (Date.now() - ext.at > 60000 && !document.querySelector('dialog[open]')) return extLoad(false) },
  }

  // ── GitHub (#github): 앱으로 GitHub 에 로그인(기기 코드)하고, 프로젝트·세션 폴더의 저장소마다 열린 PR·이슈를 읽기만, 이슈는 작업으로 가져오기 ──
  const ghs = { data: null, at: 0, busy: false }
  // 로그인 진행 {phase: wait|fail|done, code, uri, left, note, login} — 기다리는 동안 2초마다 서버에 묻는다
  const ghl = { flow: null, timer: 0 }
  async function ghLoad(fresh) {
    if (ghs.busy) return
    ghs.busy = true
    if (fresh || !ghs.data) renderGh()
    try {
      ghs.data = await HF.api(`/api/github${fresh ? '?fresh=1' : ''}`, null, { timeout: 120000 }); ghs.at = Date.now()
      // 화면을 새로 열었는데 서버가 아직 코드를 기다리는 중이면 이어서 보여 준다
      if (ghs.data.flow?.phase === 'wait' && ghl.flow?.phase !== 'wait') { ghl.flow = ghs.data.flow; ghWatch() }
    } catch (e) { HF.toast(e.message) }
    ghs.busy = false
    renderGh()
  }
  async function ghLogin() {
    try { ghl.flow = await HF.api('/api/github/login', {}, { timeout: 30000 }); renderGh(); ghWatch() } catch (e) { HF.toast(e.message) }
  }
  function ghWatch() {
    clearTimeout(ghl.timer)
    if (ghl.flow?.phase !== 'wait') return
    ghl.timer = setTimeout(async () => {
      try { ghl.flow = await HF.api('/api/github/login') } catch { /* 다음 차례에 다시 */ }
      const f = ghl.flow
      if (f?.phase === 'done') { HF.toast(`${f.login} 로 GitHub 에 로그인했어요`); ghl.flow = null; ghs.busy = false; return ghLoad(true) }
      if (f?.phase === 'wait') { const w = document.querySelector('#gh-body .gh-wait-t'); if (w) w.textContent = ghWaitText(f) } else renderGh()
      ghWatch()
    }, 2000)
  }
  async function ghCancel() {
    clearTimeout(ghl.timer)
    try { await HF.api('/api/github/login/cancel', {}) } catch { /* 서버가 알아서 시간이 지나면 멈춘다 */ }
    ghl.flow = null
    renderGh()
  }
  async function ghLogout() {
    if (!(await HF.ask({ title: 'GitHub 로그아웃', body: '이 Mac 의 키체인에 둔 GitHub 토큰을 지워요. GitHub 쪽 권한까지 거두려면 github.com → Settings → Applications 에서 hudson-fleet 을 지워 주세요.', ok: '로그아웃', danger: true }))) return
    try { await HF.api('/api/github/logout', {}); HF.toast('GitHub 에서 로그아웃했어요'); ghs.busy = false; ghLoad(true) } catch (e) { HF.toast(e.message) }
  }
  const ghWaitText = (f) => `GitHub 에서 코드를 넣기를 기다리는 중 · ${Math.max(1, Math.ceil((f.left || 0) / 60))}분 안에 넣어 주세요`
  function ghCodeCard(f) {
    const { h } = HF
    const copy = async () => { try { await navigator.clipboard.writeText(f.code); return true } catch { return false } }
    const site = (f.uri || '').replace(/^https?:\/\//, '')
    return h('section', { class: 'card gh-card gh-login' },
      h('h2', {}, 'GitHub 에서 이 코드를 넣어 주세요'),
      h('div', { class: 'gh-code', 'aria-label': `코드 ${f.code}` }, f.code),
      h('ol', { class: 'gh-steps' },
        h('li', {}, '[코드 복사하고 GitHub 열기] 를 누르면 브라우저에 ', h('span', { class: 'mono' }, site), ' 가 열려요.'),
        h('li', {}, '코드를 붙여 넣고 [Continue] → [Authorize hudson-fleet] 을 눌러요.'),
        h('li', {}, '끝나면 이 화면이 저절로 바뀌어요.')),
      h('div', { class: 'gh-login-acts' },
        h('a', { class: 'btn', href: f.uri, target: '_blank', rel: 'noopener', onclick: () => { copy() } }, '코드 복사하고 GitHub 열기'),
        h('button', { class: 'btn ghost', type: 'button', onclick: async (e) => { const b = e.currentTarget; if (await copy()) { b.textContent = '복사했어요'; setTimeout(() => { b.textContent = '코드만 복사' }, 1200) } else HF.toast('복사하지 못했어요. 코드를 보고 적어 주세요') } }, '코드만 복사'),
        h('button', { class: 'btn ghost', type: 'button', onclick: ghCancel }, '그만두기')),
      h('p', { class: 'sub gh-wait' }, h('span', { class: 'gh-spin spin', 'aria-hidden': 'true' }), h('span', { class: 'gh-wait-t' }, ghWaitText(f))))
  }
  const ago = (iso) => { const t = Date.parse(iso || ''); if (!t) return ''; const m = Math.round((Date.now() - t) / 60000); return m < 60 ? `${Math.max(m, 1)}분 전` : m < 1440 ? `${Math.round(m / 60)}시간 전` : `${Math.round(m / 1440)}일 전` }
  function renderGh() {
    const { h } = HF
    const body = $('gh-body')
    if (!body) return
    if (!$('gh-reload').dataset.on) { $('gh-reload').dataset.on = '1'; $('gh-reload').addEventListener('click', () => ghLoad(true)) }
    const d = ghs.data
    if (!d) { body.replaceChildren(h('p', { class: 'sub' }, ghs.busy ? '저장소를 찾고 PR·이슈를 읽는 중…' : '불러오지 못했어요. [새로 읽기] 를 눌러 주세요.')); return }
    const sum = $('gh-sum')
    const prN = d.repos.reduce((a, r) => a + r.prs.length, 0), isN = d.repos.reduce((a, r) => a + r.issues.length, 0)
    if (sum) sum.textContent = d.login ? `${d.login} · 저장소 ${d.repos.length} · 열린 PR ${prN} · 열린 이슈 ${isN}` : 'GitHub 에 로그인되어 있지 않아요'
    const f = ghl.flow
    // 머리 띠의 [로그아웃]: 앱으로 로그인했을 때만 (gh 의 로그인을 쓰고 있으면 앱이 지울 것이 없다)
    const acct = $('gh-acct')
    if (acct) {
      acct.hidden = !(d.login && d.source === 'app') || f?.phase === 'wait'
      acct.textContent = '로그아웃'
      acct.title = '이 Mac 키체인에 둔 GitHub 토큰을 지워요'
      acct.onclick = ghLogout
    }
    if (f?.phase === 'wait') { body.replaceChildren(ghCodeCard(f)); return }
    if (!d.login) {
      body.replaceChildren(h('section', { class: 'card gh-card gh-login' },
        h('h2', {}, 'GitHub 계정 연결'),
        h('p', {}, d.note || ''),
        f?.phase === 'fail' && f.note ? h('p', { class: 'error' }, f.note) : null,
        h('div', { class: 'gh-login-acts' }, h('button', { class: 'btn', type: 'button', disabled: !d.can_login, onclick: ghLogin }, 'GitHub 로 로그인')),
        h('p', { class: 'sub' }, d.can_login
          ? '누르면 8자리 코드가 나와요. GitHub 페이지에 그 코드를 넣으면 연결돼요. 비밀번호는 이 앱에 넣지 않고, 받은 열쇠(토큰)는 이 Mac 의 키체인에만 둬요. 이 화면은 읽기만 하고 GitHub 에 아무것도 올리지 않아요.'
          : '이 판에는 GitHub 앱 등록 정보가 없어 앱으로 로그인할 수 없어요. gh 가 깔려 있으면 터미널에서 gh auth login 으로 로그인해도 돼요.')))
      return
    }
    if (f?.phase === 'fail') { HF.toast(f.note || 'GitHub 로그인을 마치지 못했어요'); ghl.flow = null }
    if (!d.repos.length) { body.replaceChildren(h('div', { class: 'card gh-card' }, h('p', { class: 'sub' }, '프로젝트·세션 폴더에서 GitHub 저장소를 찾지 못했어요. 프로젝트에 코드 폴더를 정하거나, 저장소 폴더에서 세션을 열면 여기에 보여요.'))); return }
    const checks = { pass: ['통과', 'gh-pass'], fail: ['실패', 'gh-fail'], pending: ['도는 중', 'gh-pend'] }
    const review = { APPROVED: '승인됨', CHANGES_REQUESTED: '고칠 것 요청', REVIEW_REQUIRED: '리뷰 기다림' }
    const take = async (r, i, btn) => {
      btn.disabled = true
      try {
        const q = await HF.api('/api/github/issue-task', { repo: r.repo, number: i.number, title: i.title, labels: i.labels, url: i.url, project: r.project?.id })
        HF.toast(q.existed ? `이미 가져온 작업 #${q.id} 이에요` : `작업 #${q.id} 로 가져왔어요 (Tasks 의 남은 일)`)
        btn.textContent = `작업 #${q.id}`
      } catch (e) { HF.toast(e.message); btn.disabled = false }
    }
    const link = (url, text, cls) => h('a', { class: cls, href: url, target: '_blank', rel: 'noopener' }, text)
    body.replaceChildren(...d.repos.map((r) => h('section', { class: 'card gh-card' },
      h('div', { class: 'gh-head' },
        link(r.url, r.repo, 'gh-repo'),
        r.project ? h('span', { class: 'gh-proj' }, r.project.name) : null,
        h('span', { class: 'sub mono gh-folder', title: r.folders.join('\n') }, HF.tilde(r.folders[0])),
        h('span', { class: 'gh-links' }, link(`${r.url}/pulls`, 'PR 전체'), link(`${r.url}/issues`, '이슈 전체'))),
      h('div', { class: 'gh-cols' },
        h('div', { class: 'gh-col' },
          h('h3', {}, '열린 PR', h('span', { class: 'bcount' }, String(r.prs.length))),
          r.prs.length ? r.prs.map((p) => h('div', { class: 'gh-row' },
            h('span', { class: 'gh-num' }, `#${p.number}`),
            h('div', { class: 'ext-main' }, link(p.url, p.title, 'gh-title'), h('span', { class: 'sub' }, [p.author, p.branch, ago(p.updated)].filter(Boolean).join(' · '))),
            p.draft ? h('span', { class: 'ttag' }, '초안') : null,
            p.review && review[p.review] ? h('span', { class: 'ttag' }, review[p.review]) : null,
            p.checks ? h('span', { class: `pill ${checks[p.checks][1]}` }, h('span', { class: 'pdot', 'aria-hidden': 'true' }), checks[p.checks][0]) : null))
            : h('p', { class: 'sub' }, '열린 PR 이 없어요.')),
        h('div', { class: 'gh-col' },
          h('h3', {}, '열린 이슈', h('span', { class: 'bcount' }, String(r.issues.length))),
          r.issues.length ? r.issues.map((i) => h('div', { class: 'gh-row' },
            h('span', { class: 'gh-num' }, `#${i.number}`),
            h('div', { class: 'ext-main' }, link(i.url, i.title, 'gh-title'), h('span', { class: 'sub' }, [i.author, i.assignees.length ? `맡음 ${i.assignees.join(', ')}` : '', ago(i.updated)].filter(Boolean).join(' · '))),
            i.labels.slice(0, 3).map((l) => h('span', { class: 'ttag' }, l)),
            (() => { const b = h('button', { class: 'btn ghost sm', type: 'button', title: '이 이슈를 Tasks 의 남은 일로 가져와요 (GitHub 에는 아무것도 올리지 않아요)' }, '작업으로'); b.addEventListener('click', () => take(r, i, b)); return b })()))
            : h('p', { class: 'sub' }, '열린 이슈가 없어요.'))),
      r.errors?.length ? h('p', { class: 'error' }, r.errors.join(' · ')) : null)),
      h('p', { class: 'sub ext-foot' }, `이 화면은 읽기만 하고 GitHub 에 아무것도 올리지 않아요. ${ghs.at ? `${new Date(ghs.at).toLocaleTimeString()} 에 읽음` : ''}`))
  }
  const github = {
    async tick() { if (!ghs.data && !ghs.busy) return ghLoad(false); if (Date.now() - ghs.at > 90000) return ghLoad(false) },
  }

  return { live, para, tasks, sessions, settings, presets, extensions, github, mcpDot, menu: showMenu, find: openFinder }
})()
