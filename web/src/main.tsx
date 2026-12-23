import { useCallback, useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { TitleBar, ThemeScope, StatusBar, type Theme } from '@ait/ait-ui';
import '@ait/ait-ui/styles.css';
import { native, platform, type WindowAction, type AppRow, type AppStatus, type Diagnostics, type LaunchObservation, type ProductId, type VerifiedLocation } from './platform';
import { mergeLaunchObservations } from './launch-observations';
import './toolbox.css';

const labels: Record<AppStatus, string> = {
  planned: '待登记', registered: '已验证', missing: '文件缺失',
  changed: '文件已变化', unavailable: '验证失败',
};
const runtimeLabels: Record<string, string> = {
  registered_binary_matches_host: '注册与实际二进制匹配',
  registration_valid_binary_unverified: '已注册，实际文件待验证',
  not_registered: '未注册', below_minimum: '低于设定版本',
  registration_indeterminate: '注册状态未知', unsupported_platform: '系统不受支持',
  available: '可用', missing: '未找到', incompatible_architecture: '架构不匹配', indeterminate: '状态未知',
};

const categories: Record<string, string> = {
  control: '指挥端', server: '服务管理界面', board: '只读看板',
};
type Filter = 'all' | 'favorite' | 'registered' | 'control' | 'server' | 'board';
const filters: Array<[Filter, string]> = [
  ['all', 'AIT Pulse 套件'], ['favorite', '收藏'], ['registered', '已登记'],
  ['control', '指挥端'], ['server', '服务管理界面'], ['board', '只读看板'],
];
function storedTheme(): Theme {
  try {
    const saved = localStorage.getItem('toolbox-theme');
    return saved === 'light' || saved === 'dark' ? saved : 'system';
  } catch {
    return 'system';
  }
}

function describeLaunch(observation: LaunchObservation): string {
  if (observation.status === 'running') return '运行中 · PID ' + observation.pid;
  if (observation.status === 'observation_unavailable') return '无法继续观察 · PID ' + observation.pid;
  if (observation.exitCode === null) return '已退出，退出码不可用 · PID ' + observation.pid;
  return (observation.exitCode === 0 ? '正常退出' : '异常退出 ' + observation.exitCode) + ' · PID ' + observation.pid;
}
function App() {
  const [rows, setRows] = useState<AppRow[]>([]);
  const [theme, setTheme] = useState<Theme>(storedTheme);
  const [selected, setSelected] = useState<ProductId | null>(null);
  const [filter, setFilter] = useState<Filter>('all');
  const [query, setQuery] = useState('');
  const [version, setVersion] = useState('');
  const [status, setStatus] = useState('正在读取本机目录…');
  const [busy, setBusy] = useState(false);
  const [settings, setSettings] = useState(false);
  const [maximized, setMaximized] = useState(false);
  const windowAction = useCallback(async (action: WindowAction) => {
    const result = await platform.invoke('control_window', {action});
    if (result.ok) setMaximized(result.value);
    else if (action !== 'state') setStatus('窗口操作未完成。');
  }, []);
  useEffect(() => {
    if (!native) return;
    let frame = 0;
    const update = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => void windowAction('state'));
    };
    update();
    window.addEventListener('resize', update);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener('resize', update);
    };
  }, [windowAction]);
  const [observations, setObservations] = useState<LaunchObservation[]>([]);
  useEffect(() => {
    if (!native) return;
    let mounted = true;
    void platform.invoke('launch_observations', undefined).then(reply => {
      if (mounted && reply.ok) setObservations(previous => mergeLaunchObservations(previous, reply.value));
    });
    return () => { mounted = false; };
  }, []);
  const [diagnostics, setDiagnostics] = useState<Diagnostics | null>(null);
  const [location, setLocation] = useState<(VerifiedLocation & {id: ProductId}) | null>(null);
  const refresh = useCallback(async (announce = true) => {
    const reply = await platform.invoke('catalog_snapshot', undefined);
    if (!reply.ok) {
      if (announce) setStatus('无法读取本机目录。可从普通终端运行 ait-toolbox-preflight.exe。');
      return;
    }
    setRows(reply.value.rows);
    if (announce) setStatus(reply.value.recovered ? '已从可用备份恢复本机登记。' : '离线目录已就绪。');
  }, []);
  useEffect(() => { void refresh(); }, [refresh]);
  useEffect(() => {
    if (!native) return;
    let active = true;
    let reading = Promise.resolve();
    const readSelection = () => {
      reading = reading.then(async () => {
        if (!active) return;
        const reply = await platform.invoke('take_tray_selection', undefined);
        if (!active || !reply.ok || reply.value === null) return;
        const catalog = await platform.invoke('catalog_snapshot', undefined);
        if (!active) return;
        if (!catalog.ok) {
          setStatus('无法读取托盘所选产品的本机登记。');
          return;
        }
        setRows(catalog.value.rows);
        const entry = catalog.value.rows.find(row => row.id === reply.value && row.executable !== null);
        if (!entry) {
          setStatus('托盘所选产品的本机登记已移除。');
          return;
        }
        setFilter('all');
        setQuery('');
        setSettings(false);
        setSelected(entry.id);
        setVersion('');
        setLocation(null);
        setStatus(`已选择 ${entry.name}。`);
      });
    };
    const listener = getCurrentWebviewWindow().listen('ait-toolbox-tray-selection', readSelection);
    // Also consume an open request made before the renderer attached its listener.
    void listener.then(readSelection, readSelection);
    return () => {
      active = false;
      void listener.then(unlisten => unlisten(), () => {});
    };
  }, []);
  const watchLaunches = observations.some(observation => observation.status === 'running');
  useEffect(() => {
    if (!native || !watchLaunches) return;
    let active = true;
    let reading = false;
    const poll = async () => {
      if (reading) return;
      reading = true;
      const reply = await platform.invoke('launch_observations', undefined);
      reading = false;
      if (!active || !reply.ok) return;
      setObservations(previous => mergeLaunchObservations(previous, reply.value));
    };
    const timer = window.setInterval(() => void poll(), 500);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [watchLaunches]);
  const chooseTheme = (selected: Theme) => {
    setTheme(selected);
    try {
      if (selected === 'system') localStorage.removeItem('toolbox-theme');
      else localStorage.setItem('toolbox-theme', selected);
    } catch {
      setStatus('当前外观已切换，无法保存下次启动的偏好。');
    }
  };
  const diagnose = async () => {
    if (busy) return;
    setBusy(true);
    const reply = await platform.invoke('runtime_diagnostics', undefined);
    setDiagnostics(reply.ok ? reply.value : null);
    setStatus(reply.ok ? '本机环境诊断已更新。' : '环境诊断无法读取。可在终端运行独立预检。');
    setBusy(false);
  };
  const visible = rows.filter(row => {
    const matches = filter === 'all' || (filter === 'favorite' ? row.favorite
      : filter === 'registered' ? row.executable !== null : row.category === filter);
    const key = query.trim().toLowerCase();
    return matches && (!key || [row.name, categories[row.category], row.version, labels[row.status]]
      .some(value => value?.toLowerCase().includes(key)));
  });
  const item = visible.find(row => row.id === selected) ?? visible[0];
  const lastLaunch = observations.find(observation => observation.id === item?.id);

  const act = async (action: 'enroll' | 'favorite' | 'launch' | 'reveal' | 'forget') => {
    if (!item || busy) return;
    setBusy(true);
    if (action === 'reveal') setLocation(null);
    const input = {id:item.id};
    if (action === 'launch') {
      const launch = await platform.invoke('launch_application', input);
      if (!launch.ok) {
        const reason = launch.error.code;
        setStatus(reason === 'invalid' ? '请先登记当前安装版本。'
          : reason === 'forbidden' ? '程序路径或身份无法核验，请重新登记。'
            : '本机启动未完成。请检查环境预检后重试。');
      } else if (!launch.value) {
        setStatus('已取消启动。');
      } else {
        const observation = launch.value;
        setObservations(previous => mergeLaunchObservations(previous, [observation]));
        setStatus('已确认启动，进程 PID ' + observation.pid + '。');
      }
      await refresh(false);
      setBusy(false);
      return;
    }
    const reply = action === 'enroll' ? await platform.invoke('select_application', {...input, version:version.trim() || null})
      : action === 'favorite' ? await platform.invoke('favorite_application', {...input, favorite:!item.favorite})
      : action === 'reveal' ? await platform.invoke('reveal_location', input)
      : await platform.invoke('forget_application', input);
    if (!reply.ok) {
      setStatus(reply.error.code === 'invalid' ? '不能登记该文件。请选择可访问的本地 Windows 程序。'
        : reply.error.code === 'forbidden' ? '登记内容已改变或权限不足，请检查并重新登记。'
          : '本机操作未完成。可检查登记状态和环境预检。');
    } else if (action === 'reveal') {
      const verified = reply.value;
      if (verified && typeof verified === 'object' && 'folder' in verified) {
        setLocation({id: item.id, ...verified});
        if (verified.status === 'opened') {
          setStatus('已在 Windows 资源管理器中定位登记程序。');
        } else {
          const code = verified.hresult === null ? '' : '（0x' + verified.hresult.toString(16).padStart(8,'0').toUpperCase() + '）';
          const reasons = {com_unavailable:'系统 Shell 组件当前不可用',
            item_unavailable:'资源管理器无法解析已登记位置',shell_rejected:'资源管理器拒绝交接'};
          setStatus(reasons[verified.status] + code + '。');
        }
      }
    } else {
      if ((action === 'enroll' || action === 'forget') && reply.value !== null) setLocation(null);
      setStatus(reply.value === null ? '已取消。' : '本机登记已更新。');
      if (action === 'enroll' && reply.value !== null) setVersion('');
    }
    await refresh(false);
    setBusy(false);
  };

  return <ThemeScope theme={theme} density="comfortable" className="toolbox">
    <header className="top">
      <TitleBar className="toolbox-titlebar"
        dragAttributes={native ? {
          className: 'toolbox-titlebar-drag',
          onMouseDown: event => {
            if (event.button === 0 && event.detail <= 2) {
              event.preventDefault();
              void windowAction(event.detail === 2 ? 'toggle_maximize' : 'drag');
            }
          }
        } : undefined}
        title={<span className="brand"><span aria-hidden="true" className="brand-mark">A</span>AIT Toolbox</span>}
        actions={<div className="toolbox-titlebar-actions">
          <button className="quiet toolbox-settings" type="button" aria-expanded={settings}
            onClick={() => setSettings(!settings)}>设置</button>
          {native && <div className="toolbox-window-controls" role="group" aria-label="窗口操作">
            <button type="button" aria-label="最小化窗口" title="最小化窗口" onClick={() => void windowAction('minimize')}>
              <span aria-hidden="true" className="caption-glyph caption-minimize" />
            </button>
            <button type="button" aria-label={maximized ? '还原窗口' : '最大化窗口'}
              title={maximized ? '还原窗口' : '最大化窗口'} onClick={() => void windowAction('toggle_maximize')}>
              <span aria-hidden="true" className={maximized ? 'caption-glyph caption-restore' : 'caption-glyph caption-maximize'} />
            </button>
            <button type="button" aria-label="关闭窗口" title="关闭窗口" className="caption-close"
              onClick={() => void windowAction('close')}>
              <span aria-hidden="true" className="caption-glyph caption-dismiss" />
            </button>
          </div>}
        </div>} />
    </header>
    <main className="workspace" tabIndex={0} aria-label="软件目录工作区">
      <aside className="navigation">
        <nav aria-label="分类和收藏">
          {filters.map(([id,label]) => <button key={id} type="button" aria-pressed={filter === id}
            onClick={() => setFilter(id)}>{label}</button>)}
        </nav>
      </aside>
      <section className="catalog" aria-label="本机产品">
        <div className="catalog-heading">
          <h1>AIT Pulse 本机程序</h1>
          <label htmlFor="app-search" className="visually-hidden">搜索产品</label>
          <input id="app-search" type="search" placeholder="搜索产品" value={query} onChange={event => setQuery(event.target.value)} />
        </div>
        <ul className="entries">
          {visible.map(row => <li key={row.id}><button type="button" className="entry" aria-pressed={row.id === item?.id}
            onClick={() => {setSelected(row.id);setVersion('');}}>
            <span className="entry-main"><strong>{row.name}</strong><span>{categories[row.category]}</span></span>
            <span className={'state state-'+row.status}>{labels[row.status]}</span>
          </button></li>)}
        </ul>
        {visible.length === 0 && <p className="empty">当前视图没有匹配的产品。</p>}
      </section>
      <section className="details" aria-label="产品详情">
        {settings ? <>
          <h2>设置</h2>
          <label htmlFor="theme">外观</label>
          <select id="theme" value={theme} onChange={event => chooseTheme(event.target.value as Theme)}>
            <option value="system">跟随系统</option><option value="light">浅色</option><option value="dark">深色</option>
          </select>
          <h3>环境诊断</h3>
          <button type="button" disabled={busy} onClick={() => void diagnose()}>读取本机环境</button>
          {diagnostics && <dl>
            <dt>Windows 架构</dt><dd>{diagnostics.nativeWindowsArchitecture}</dd>
            <dt>WebView2</dt><dd>{runtimeLabels[diagnostics.webview2.status] ?? '状态未知'}
              {diagnostics.webview2.version && ' · ' + diagnostics.webview2.version}
              {diagnostics.webview2.binaryArchitecture && ' · ' + diagnostics.webview2.binaryArchitecture}
            </dd>
            {diagnostics.vcSystemFiles.map(file => <div key={file.name}>
              <dt>{file.name}</dt><dd>{runtimeLabels[file.status]}
                {file.architecture && ' · ' + file.architecture}{file.version && ' · ' + file.version}
              </dd>
            </div>)}
          </dl>}
          <p>工作台无法启动时，从命令提示符运行 <code>ait-toolbox-preflight.exe</code>。</p>
        </> : item ? <>
          <h2>{item.name}</h2>
          <dl>
            <dt>状态</dt><dd>{labels[item.status]}</dd>
            <dt>版本</dt><dd>{item.version ?? '未知'}</dd>
            <dt>程序位置</dt><dd className="path">{item.executable ?? '尚未登记'}</dd>
            {lastLaunch && <><dt>最近启动</dt><dd>{describeLaunch(lastLaunch)}</dd></>}
            {location?.id === item.id && location.executable === item.executable && item.status === 'registered' &&
              <><dt>已验证目录</dt><dd className="path">{location.folder}</dd></>}
          </dl>
          <div className="primary-actions">
            <button className="primary" type="button" disabled={busy || item.status !== 'registered' || item.version === null}
              onClick={() => void act('launch')}>启动应用</button>
            <button type="button" disabled={busy || item.status !== 'registered'} onClick={() => void act('reveal')}>在资源管理器中定位</button>
          </div>
          <div className="management">
            {item.status === 'registered' && item.version === null && <p>启动前请重新登记已安装的版本。</p>}
            <label htmlFor="record-version">安装版本</label>
            <input id="record-version" maxLength={64} value={version} onChange={event => setVersion(event.target.value)} />
            <button type="button" disabled={busy} onClick={() => void act('enroll')}>{item.executable ? '重新选择程序' : '选择程序'}</button>
            <button type="button" disabled={busy} aria-pressed={item.favorite}
              onClick={() => void act('favorite')}>{item.favorite ? '取消收藏' : '加入收藏'}</button>
            {item.executable && <button type="button" className="quiet" disabled={busy} onClick={() => void act('forget')}>移除登记</button>}
          </div>
        </> : <p className="empty">选择一个产品查看本机状态。</p>}
      </section>
    </main>
    <StatusBar ariaLabel="目录状态"><span role="status">{status}</span></StatusBar>
  </ThemeScope>;
}
const host = document.getElementById('app');
if (host) createRoot(host).render(<App />);
