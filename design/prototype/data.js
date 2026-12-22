/*
 * PSMate 设计稿的示例数据。
 * 全部是编的：服务名、端口、内存、日志都只是为了让原型看起来像真的，不对应任何真实机器。
 * 每次调用 SEED.build() 都会生成一份新的，时间以"现在"为基准往回推。
 */
(function () {
  'use strict';

  // 谁启动的。color 用在列表第二行那个小圆点上。
  const LAUNCHERS = {
    codex:  { name: 'Codex',       color: '#1f1f1f' },
    zcode:  { name: 'ZCode',       color: '#7a5cff' },
    claude: { name: 'Claude Code', color: '#d97757' },
    idea:   { name: 'IDEA',        color: '#6b8afb' },
    term:   { name: '终端',        color: '#8e8e93' },
    docker: { name: 'Docker',      color: '#2496ed' },
    system: { name: '系统',        color: '#8e8e93' },
  };

  // 分类。cat 是自动识别出来的，识别错了用户可以右键手动改（catManual）。
  const CATS = { frontend: '前端', backend: '后端', resident: '常驻', other: '其他' };

  // 服务类型。mono 是图标块里的字，tick 是演示时随机追加的日志行。
  const RUNTIMES = {
    java:   { mono: 'J',  ready: 'c.r.a.RuoYiApplication : Started RuoYiApplication in 9.8 seconds (process running for 10.6)',
      tick: [
        'c.r.q.s.impl.SysJobServiceImpl : 定时任务 enterpriseSync 执行完成，耗时 1.21s',
        'GET /system/user/list 200 8ms',
        'GET /monitor/online/list 200 6ms',
        'HikariPool-1 - Pool stats (total=10, active=2, idle=8, waiting=0)',
      ] },
    vite:   { mono: 'V',  ready: 'VITE v5.4.11  ready in 248 ms',
      tick: [
        '[vite] hmr update /src/views/Enterprise/index.vue',
        '[vite] hmr update /src/components/ContactDrawer.vue?vue&type=style',
        'page reload src/router/index.ts',
        'GET /api/dev/enterprise/list 200 9ms',
      ] },
    node:   { mono: 'N',  ready: 'server listening on http://127.0.0.1:4321',
      tick: [
        '"GET /health" 200 1ms',
        '"POST /render" 201 84ms',
        'rendered 12 pages in 0.4s',
      ] },
    python: { mono: 'Py', ready: 'INFO:     Application startup complete.',
      tick: [
        '127.0.0.1:51802 - "POST /predict HTTP/1.1" 200',
        '127.0.0.1:51802 - "GET /health HTTP/1.1" 200',
        'batch done, 24 items, 0.8s',
      ] },
    docker: { mono: 'D',  ready: 'funasr  | server started, waiting for connections',
      tick: [
        'runtime | connection from 127.0.0.1:51431 accepted',
        'runtime | decode done, audio 1.1s, 18 chars',
      ] },
    pg:     { mono: 'Pg', ready: 'database system is ready to accept connections',
      tick: [
        'CST [4821] LOG:  checkpoint complete: wrote 12 buffers',
        'CST [4821] LOG:  automatic vacuum of table "public.enterprise": index scans: 1',
      ] },
    redis:  { mono: 'Re', ready: 'Ready to accept connections tcp',
      tick: [
        'DB saved on disk: 0.011 seconds',
        '0 clients connected (0 slaves), 1.2M bytes in use',
      ] },
    ollama: { mono: 'Ol', ready: 'Listening on 127.0.0.1:11434',
      tick: [
        '[GIN] 2026/12/22 - 21:31:40 | 200 |  0.812s |       127.0.0.1 | POST     "/api/chat"',
      ] },
    tunnel: { mono: 'Tu', ready: 'login to server success, get run id [a1c0e2]',
      tick: ['[proxy] new work connection from 10.0.0.8:51234'] },
  };

  function build() {
    const now = Date.now();
    const at = (daysAgo, hh, mm) => {
      const d = new Date(now - daysAgo * 86400000);
      d.setHours(hh, mm, 0, 0);
      return d.getTime();
    };

    // 分组只有手动建的。这里预置一个，是为了演示“一个组里可以有不同分类”。
    const groups = [{ id: 'voice', name: '语音模型' }];

    // project 是服务所在 git 仓库的根目录名；名字里已经带了项目名的，行上就不再重复显示。
    const services = [
      {
        id: 'park-admin', name: 'ruoyi-admin', project: 'xh-park-platform', cat: 'backend',
        runtime: 'java', runtimeLabel: 'Java 21, Spring Boot',
        port: 9201, pid: 22114, launcher: 'zcode',
        startedAt: now - 12000, status: 'running', mem: 486, baseMem: 486, cpu: 3.2,
        restartable: true, logSource: 'svc', cmd: 'java -jar ruoyi-admin/target/ruoyi-admin.jar --spring.profiles.active=dev',
        isNew: true, warnings: [], group: null,
      },
      {
        id: 'billing-api', name: 'billing-api', project: 'portal-backend', cat: 'backend',
        runtime: 'java', runtimeLabel: 'Java 21, Spring Boot',
        port: 8090, pid: 30512, launcher: 'codex',
        startedAt: now - 26000, status: 'starting', mem: 96, baseMem: 384, cpu: 38,
        restartable: true, logSource: 'svc', cmd: 'mvn spring-boot:run -pl billing-api', warnings: [], group: null,
      },
      {
        id: 'portal-web', name: 'portal-web', project: 'portal-backend', cat: 'frontend',
        runtime: 'vite', runtimeLabel: 'Vue, Vite',
        port: 5174, pid: 22930, launcher: 'zcode',
        startedAt: now - 58000, status: 'running', mem: 116, baseMem: 116, cpu: 0.6,
        restartable: true, logSource: 'svc', cmd: 'npm run dev',
        warnings: [{ k: 'port', kind: 'warn', text: '5173 被占', tip: '5173 被别的项目占了，Vite 自动换成了 5174。' }], group: null,
      },
      {
        id: 'search-worker', name: 'search-worker', project: 'irs-tools', cat: 'backend',
        runtime: 'python', runtimeLabel: 'Python 3.11',
        port: 8000, pid: 30177, launcher: 'term',
        startedAt: now - 2 * 60000 - 8000, status: 'running', mem: 206, baseMem: 206, cpu: 1.2,
        restartable: true, logSource: 'none', cmd: 'python -m worker.main', warnings: [], group: null,
      },
      {
        id: 'xh-admin', name: 'ruoyi-admin', project: 'xh-integrated-platform', cat: 'backend',
        runtime: 'java', runtimeLabel: 'Java 8, Spring Boot',
        port: 8080, pid: 9184, launcher: 'idea',
        startedAt: now - 3 * 3600000 - 10 * 60000, status: 'running', mem: 712, baseMem: 712, cpu: 1.1,
        restartable: false, logSource: 'none', cmd: '', warnings: [], group: null,
      },
      {
        id: 'hotline-admin', name: 'hotline-admin', project: 'hotline-aicc', cat: 'backend',
        runtime: 'java', runtimeLabel: 'Java 21, Spring Boot',
        port: 8088, pid: 18320, launcher: 'codex',
        startedAt: now - 3 * 3600000 - 14 * 60000, status: 'running', mem: 412, baseMem: 412, cpu: 0.8,
        restartable: true, logSource: 'file', logFile: 'logs/hotline-admin.log',
        cmd: 'java -jar hotline-admin/target/hotline-admin-1.0.0.jar --spring.profiles.active=local',
        warnings: [{ k: 'dup', kind: 'warn', text: '2 个实例', tip: 'IDEA 里还跑着一份（pid 4471），没监听端口。停掉这一份不影响那一份。' }], group: null,
      },
      {
        id: 'emotion', name: 'emotion', project: 'hotline-aicc', cat: 'backend',
        runtime: 'python', runtimeLabel: 'Python 3.12',
        port: 18081, pid: 0, launcher: 'term',
        startedAt: at(0, 9, 8), stoppedAt: at(0, 9, 12), status: 'failed', mem: 0, baseMem: 1900, cpu: 0,
        restartable: true, logSource: 'file', logFile: 'logs/emotion.log',
        cmd: 'venv/bin/python server.py --model emotion2vec+ --port 18081',
        warnings: [{ k: 'exit', kind: 'err', text: '退出码 137', tip: '进程被强制结束，常见原因是内存不足，或者被人手动 kill。' }], group: 'voice',
      },
      {
        id: 'tts', name: 'tts', project: 'hotline-aicc', cat: 'backend',
        runtime: 'python', runtimeLabel: 'Python 3.12, Uvicorn',
        port: 8900, pid: 4471, launcher: 'claude', orphan: true,
        startedAt: at(1, 21, 14), status: 'running', mem: 1843, baseMem: 1843, cpu: 0.2,
        restartable: true, logSource: 'file', logFile: 'logs/tts.log',
        cmd: 'python -m uvicorn server:app --port 8900',
        warnings: [{ k: 'orphan', kind: 'warn', text: '孤儿进程', tip: '启动它的 Claude Code 会话已经结束，这个进程没人管了，占 1.8 GB。' }], group: 'voice',
      },
      {
        id: 'funasr', name: 'funasr', project: 'hotline-aicc', cat: 'resident',
        runtime: 'docker', runtimeLabel: 'Docker, FunASR',
        port: 10095, pid: 0, launcher: 'docker',
        startedAt: at(1, 18, 20), status: 'running', mem: 2148, baseMem: 2148, cpu: 3.1,
        restartable: true, logSource: 'docker', cmd: 'docker compose up -d funasr', warnings: [], group: 'voice',
      },
      {
        id: 'hotline-realtime', name: 'hotline-realtime', project: 'hotline-aicc', cat: 'backend',
        runtime: 'java', runtimeLabel: 'Java 21, Spring Boot',
        port: 8089, pid: 18320, launcher: 'idea',
        startedAt: at(1, 18, 2), status: 'running', mem: 386, baseMem: 386, cpu: 1.2,
        restartable: false, logSource: 'none', cmd: '', warnings: [], group: null,
      },
      {
        id: 'docs-preview', name: 'docs-preview', project: 'irs-tools', cat: 'frontend',
        runtime: 'node', runtimeLabel: 'Node.js 22, VitePress',
        port: 3000, pid: 0, launcher: 'term',
        startedAt: at(1, 17, 5), stoppedAt: at(1, 18, 40), status: 'stopped', mem: 0, baseMem: 88, cpu: 0,
        restartable: true, logSource: 'svc', cmd: 'npm run docs:preview', warnings: [], group: null,
      },
      {
        id: 'frpc', name: 'frpc', project: '', cat: 'other',
        runtime: 'tunnel', runtimeLabel: 'frpc 0.61, 内网穿透',
        port: 7400, pid: 7712, launcher: 'term',
        startedAt: at(2, 9, 2), status: 'running', mem: 9, baseMem: 9, cpu: 0,
        restartable: true, logSource: 'none', cmd: 'frpc -c frpc.toml', warnings: [], group: null,
      },
      {
        id: 'postgres', name: 'PostgreSQL', project: '', cat: 'resident', runtime: 'pg', runtimeLabel: 'PostgreSQL 17', via: 'launchd',
        port: 5432, pid: 4821, launcher: 'system',
        startedAt: at(3, 9, 12), status: 'running', mem: 198, baseMem: 198, cpu: 0.2,
        restartable: true, logSource: 'file', logFile: 'postgresql@17.log',
        cmd: 'launchctl kickstart -k gui/501/com.postgresql.pg17', warnings: [], group: null,
      },
      {
        id: 'redis', name: 'Redis', project: '', cat: 'resident', runtime: 'redis', runtimeLabel: 'Redis 7', via: 'Homebrew',
        port: 6379, pid: 4790, launcher: 'system',
        startedAt: at(3, 9, 12), status: 'running', mem: 24, baseMem: 24, cpu: 0.1,
        restartable: true, logSource: 'file', logFile: 'redis.log',
        cmd: 'brew services restart redis', warnings: [], group: null,
      },
      {
        id: 'ollama', name: 'Ollama', project: '', cat: 'resident', runtime: 'ollama', runtimeLabel: 'Ollama 0.5', via: 'launchd',
        port: 11434, pid: 4766, launcher: 'system',
        startedAt: at(3, 9, 11), status: 'running', mem: 36, baseMem: 36, cpu: 0,
        restartable: true, logSource: 'file', logFile: 'ollama.log',
        cmd: 'launchctl kickstart -k gui/501/com.ollama.server', warnings: [], group: null,
      },
    ];

    // 日志：[级别, 内容]，越靠后越新。时间按"多少秒前"倒推。
    let clock = now - 90 * 1000;
    const line = (lv, msg, gap) => {
      clock += (gap || 9) * 1000;
      return { t: clock, lv, msg };
    };
    const make = (rows) => rows.map((r) => line(r[0], r[1], r[2]));

    const logs = {
      'park-admin': make([
        ['INFO', "o.s.b.w.embedded.TomcatWebServer : Tomcat started on port 9201 (http) with context path ''"],
        ['INFO', 'c.r.a.RuoYiApplication : Started RuoYiApplication in 9.8 seconds (process running for 10.6)'],
        ['INFO', 'com.zaxxer.hikari.HikariDataSource : HikariPool-1 - Start completed.'],
        ['INFO', 'c.r.q.s.impl.EnterpriseServiceImpl : 同步市级数据完成，共 128 条，跳过 2 条（id=1042、1107）'],
        ['WARN', 'c.r.q.s.impl.ContactServiceImpl : 联系人 20431 缺少手机号，已跳过短信通知'],
        ['INFO', 'c.r.q.s.impl.SysJobServiceImpl : 定时任务 enterpriseSync 执行完成，耗时 1.24s'],
        ['ERROR', 'c.r.f.w.c.GlobalExceptionHandler : GET /system/user/list 未登录，返回 401（requestId 7f3a）'],
        ['INFO', 'c.r.q.s.impl.SysJobServiceImpl : 定时任务 enterpriseSync 执行完成，耗时 1.18s'],
      ]),
      'billing-api': make([
        ['INFO', 'c.p.b.BillingApiApplication : Starting BillingApiApplication v1.0.0 using Java 21.0.9', 0.2],
        ['INFO', 'c.p.b.BillingApiApplication : The following 2 profiles are active: "local", "dev"', 0.4],
        ['INFO', 'o.s.b.w.e.t.TomcatWebServer : Tomcat initialized with port 8090 (http)', 0.9],
        ['INFO', 'c.z.h.HikariDataSource : HikariPool-1 - Starting...', 1.1],
      ]),
      'portal-web': make([
        ['WARN', 'Port 5173 is in use, trying another one...'],
        ['INFO', 'VITE v5.4.11  ready in 312 ms'],
        ['INFO', '➜  Local:   http://localhost:5174/'],
        ['INFO', '[vite] hmr update /src/views/Billing/List.vue'],
      ]),
      'hotline-admin': make([
        ['INFO', "o.s.b.w.embedded.TomcatWebServer : Tomcat started on port 8088 (http) with context path ''"],
        ['INFO', 'c.h.a.HotlineAdminApplication : Started HotlineAdminApplication in 8.412 seconds (process running for 9.3)'],
        ['INFO', 'com.zaxxer.hikari.HikariDataSource : HikariPool-1 - Start completed.'],
        ['INFO', 'c.h.a.w.s.SyncJob : 定时任务 enterpriseSync 执行完成，耗时 1.24s'],
      ]),
      tts: make([
        ['INFO', 'Started server process [4471]'],
        ['INFO', 'Waiting for application startup.'],
        ['INFO', 'Application startup complete.'],
        ['INFO', 'Uvicorn running on http://127.0.0.1:8900 (Press CTRL+C to quit)'],
        ['INFO', '127.0.0.1:52114 - "POST /v1/audio/speech HTTP/1.1" 200'],
        ['INFO', 'kokoro: synthesized 3.2s audio in 0.41s'],
      ]),
      funasr: make([
        ['INFO', 'funasr  | model: paraformer-large, runtime 3.2s'],
        ['INFO', 'runtime | connection from 127.0.0.1:51422 accepted'],
        ['INFO', 'runtime | decode done, audio 2.4s, 36 chars'],
        ['WARN', 'runtime | wav silence detected, skip'],
      ]),
      emotion: make([
        ['INFO', 'loading emotion2vec+ ... done (4.1s)'],
        ['INFO', 'Uvicorn running on http://127.0.0.1:18081'],
        ['INFO', '127.0.0.1:51802 - "POST /predict HTTP/1.1" 200'],
        ['WARN', 'memory 1.9 GB, near limit'],
      ]),
      postgres: make([
        ['INFO', '2026-12-19 09:12:01.482 CST [4821] LOG:  database system is ready to accept connections'],
        ['INFO', '2026-12-22 21:28:44.110 CST [4821] LOG:  checkpoint complete: wrote 12 buffers'],
      ]),
      redis: make([
        ['INFO', 'Ready to accept connections tcp'],
        ['INFO', 'DB saved on disk: 0.012 seconds'],
      ]),
      ollama: make([
        ['INFO', 'Listening on 127.0.0.1:11434 (version 0.5.4)'],
        ['INFO', '[GIN] 2026/12/22 - 09:14:02 | 200 |  1.234s |       127.0.0.1 | POST     "/api/generate"'],
      ]),
    };

    return { groups, services, logs };
  }

  window.SEED = { build, LAUNCHERS, RUNTIMES, CATS };
})();
