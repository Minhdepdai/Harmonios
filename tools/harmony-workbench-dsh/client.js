window.__ModuleLoader__.load({
  id: '@local/harmony-workbench',
  factory(require) {
    const React = require('react');
    const h = React.createElement;
    const NS = 'harmony-workbench';
    const PANEL_ID = 'harmony-workbench';
    const HOST_RPC = '/harmony-workbench/rpc';
    const SCRCPY_RPC = '/dsh-scrcpy/rpc';

    const zh = {
      panel: '鸿蒙工作台',
      title: '鸿蒙设备工作台',
      subtitle: '应用管理与真机控制',
      refresh: '刷新',
      refreshing: '刷新中…',
      selectDevice: '选择设备',
      noDevice: '未检测到鸿蒙设备',
      noDeviceHint: '请开启开发者模式和 USB 调试，或通过 hdc tconn 连接设备后刷新。',
      deviceConnected: '设备在线',
      wireless: '无线',
      wired: '有线',
      userApps: '用户应用',
      allApps: '全部应用',
      searchApps: '搜索应用名称或包名…',
      appsCount: '{count} 个应用',
      loadingApps: '正在读取设备应用…',
      emptyApps: '没有匹配的应用',
      emptyAppsHint: '试试其他关键词，或切换到“全部应用”。',
      appDetails: '应用详情',
      bundle: '包名',
      version: '版本',
      ability: '入口 Ability',
      launch: '启动',
      launching: '启动中…',
      launched: '已启动 {name}',
      launchHint: '应用已启动。连接画面后即可在右侧查看和操作。',
      detailsFailed: '读取应用详情失败',
      connect: '连接画面',
      connecting: '正在连接…',
      disconnect: '断开',
      live: '实时画面',
      native: '原画',
      notMirroring: '真机画面',
      connectHint: '连接后可点击、滑动并控制手机。应用列表无需投屏也可使用。',
      coreMissing: '未检测到 scrcpy 鸿蒙 Provider。应用管理仍可使用；安装 core 与 provider 后可投屏。',
      screenWait: '正在等待设备画面…',
      screenSwipe: '等待首帧；如长时间无画面，请滑动一下手机屏幕。',
      streamClosed: '画面连接已断开',
      streamError: '画面连接异常',
      frames: '{frames} 帧 · {mb} MB',
      idleSeconds: '画面无变化 {seconds} 秒',
      inputPlaceholder: '先在手机上聚焦输入框，再输入文字…',
      send: '输入',
      screenshot: '截图',
      shotSaving: '截图中…',
      shotSaved: '截图已保存到下载目录',
      back: '返回',
      home: '主页',
      volumeUp: '音量+',
      volumeDown: '音量−',
      power: '电源',
      controls: '手机控制',
      inputLabel: '文本输入',
      clearNotice: '关闭提示',
      unknown: '未知',
      systemApp: '系统',
      atomicApp: '元服务',
      loading: '加载中…',
      retry: '重试',
      refreshApps: '刷新应用列表',
      noAppSelected: '选择应用可查看详情',
      touchHint: '在画面上点击或拖动，即可直接操作手机',
    };
    const en = {
      panel: 'HarmonyOS',
      title: 'HarmonyOS Workbench',
      subtitle: 'Apps and real-device control',
      refresh: 'Refresh',
      refreshing: 'Refreshing…',
      selectDevice: 'Select device',
      noDevice: 'No HarmonyOS device detected',
      noDeviceHint: 'Enable developer mode and USB debugging, or connect with hdc tconn, then refresh.',
      deviceConnected: 'Online',
      wireless: 'Wi-Fi',
      wired: 'USB',
      userApps: 'User apps',
      allApps: 'All apps',
      searchApps: 'Search app names or bundles…',
      appsCount: '{count} apps',
      loadingApps: 'Reading apps from the device…',
      emptyApps: 'No matching apps',
      emptyAppsHint: 'Try another search, or switch to “All apps”.',
      appDetails: 'App details',
      bundle: 'Bundle',
      version: 'Version',
      ability: 'Entry ability',
      launch: 'Launch',
      launching: 'Launching…',
      launched: 'Launched {name}',
      launchHint: 'The app is open. Connect the display to see and control it here.',
      detailsFailed: 'Could not read app details',
      connect: 'Connect display',
      connecting: 'Connecting…',
      disconnect: 'Disconnect',
      live: 'Live display',
      native: 'Native',
      notMirroring: 'Real-device display',
      connectHint: 'Connect to tap, swipe and control the phone. App management works without mirroring.',
      coreMissing: 'The HarmonyOS scrcpy provider is unavailable. App management still works; install the core and provider for mirroring.',
      screenWait: 'Waiting for the device display…',
      screenSwipe: 'Waiting for the first frame. Swipe the phone screen if it stays blank.',
      streamClosed: 'Display disconnected',
      streamError: 'Display connection error',
      frames: '{frames} frames · {mb} MB',
      idleSeconds: 'No visual change for {seconds}s',
      inputPlaceholder: 'Focus a field on the phone, then enter text…',
      send: 'Type',
      screenshot: 'Capture',
      shotSaving: 'Capturing…',
      shotSaved: 'Screenshot saved to Downloads',
      back: 'Back',
      home: 'Home',
      volumeUp: 'Vol+',
      volumeDown: 'Vol−',
      power: 'Power',
      controls: 'Phone controls',
      inputLabel: 'Text input',
      clearNotice: 'Dismiss notification',
      unknown: 'Unknown',
      systemApp: 'System',
      atomicApp: 'Atomic',
      loading: 'Loading…',
      retry: 'Retry',
      refreshApps: 'Refresh app list',
      noAppSelected: 'Select an app to see its details',
      touchHint: 'Tap or drag on the display to control the phone',
    };

    const CSS = `
.hmos-root{height:100%;min-height:0;display:flex;flex-direction:column;background:var(--dsw-alias-bg-base);color:var(--dsw-alias-label-primary);font-size:13px;line-height:20px;overflow:hidden}
.hmos-root *{box-sizing:border-box}
.hmos-header{min-height:68px;padding:12px 20px;display:flex;align-items:center;gap:16px;border-bottom:1px solid var(--dsw-alias-border-l1);flex:none}
.hmos-heading{min-width:0;flex:1}
.hmos-title{font-size:18px;line-height:26px;font-weight:600;letter-spacing:-.01em}
.hmos-subtitle{font-size:12px;color:var(--dsw-alias-label-secondary);margin-top:1px}
.hmos-header-actions{display:flex;align-items:center;gap:8px}
.hmos-select{height:32px;max-width:240px;min-width:150px;padding:0 30px 0 10px;border:1px solid var(--dsw-alias-border-l2);border-radius:8px;background:var(--dsw-alias-bg-layer-1);color:var(--dsw-alias-label-primary);font:inherit;font-size:12px;outline:none}
.hmos-select:focus{border-color:var(--dsw-alias-brand-primary)}
.hmos-btn{min-height:32px;padding:0 12px;border-radius:8px;border:1px solid var(--dsw-alias-border-l2);background:var(--dsw-alias-bg-layer-1);color:var(--dsw-alias-label-primary);font:inherit;font-size:12px;font-weight:500;display:inline-flex;align-items:center;justify-content:center;gap:6px;cursor:pointer;white-space:nowrap;transition:background .15s ease,border-color .15s ease}
.hmos-btn:hover:not(:disabled){background:var(--dsw-alias-bg-layer-2);border-color:var(--dsw-alias-brand-primary)}
.hmos-btn:focus-visible,.hmos-icon-btn:focus-visible,.hmos-app-row:focus-visible{outline:2px solid var(--dsw-alias-brand-primary);outline-offset:2px}
.hmos-btn:disabled{opacity:.5;cursor:not-allowed}
.hmos-btn-primary{background:var(--dsw-alias-brand-primary);border-color:var(--dsw-alias-brand-primary);color:var(--dsw-alias-bg-base)}
.hmos-btn-primary:hover:not(:disabled){background:var(--dsw-alias-brand-primary);opacity:.88}
.hmos-btn-quiet{background:transparent;border-color:transparent;color:var(--dsw-alias-label-secondary)}
.hmos-icon-btn{width:32px;height:32px;padding:0;border:0;border-radius:8px;background:transparent;color:var(--dsw-alias-label-secondary);display:inline-flex;align-items:center;justify-content:center;cursor:pointer;flex:none}
.hmos-icon-btn:hover:not(:disabled){background:var(--dsw-alias-bg-layer-2);color:var(--dsw-alias-label-primary)}
.hmos-icon-btn:disabled{opacity:.45;cursor:not-allowed}
.hmos-workspace{flex:1;min-height:0;display:grid;grid-template-columns:340px minmax(0,1fr)}
.hmos-apps-panel{min-width:0;min-height:0;display:flex;flex-direction:column;border-right:1px solid var(--dsw-alias-border-l1);background:var(--dsw-alias-bg-layer-1)}
.hmos-apps-toolbar{padding:14px 14px 10px;flex:none}
.hmos-section-line{display:flex;align-items:center;justify-content:space-between;gap:8px;margin-bottom:10px}
.hmos-section-title{font-size:13px;font-weight:600}
.hmos-count{font-size:11px;color:var(--dsw-alias-label-secondary)}
.hmos-segment{display:flex;padding:2px;border-radius:8px;background:var(--dsw-alias-bg-layer-2);margin-bottom:10px}
.hmos-segment-btn{flex:1;height:26px;border:0;border-radius:6px;background:transparent;color:var(--dsw-alias-label-secondary);font:inherit;font-size:11px;cursor:pointer}
.hmos-segment-btn[data-active=true]{background:var(--dsw-alias-bg-layer-1);color:var(--dsw-alias-label-primary);font-weight:600}
.hmos-search-wrap{position:relative;display:flex;align-items:center}
.hmos-search-icon{position:absolute;left:10px;color:var(--dsw-alias-label-secondary);pointer-events:none}
.hmos-search{width:100%;height:34px;padding:0 10px 0 32px;border:1px solid var(--dsw-alias-border-l1);border-radius:8px;background:var(--dsw-alias-bg-base);color:var(--dsw-alias-label-primary);font:inherit;font-size:12px;outline:none}
.hmos-search:focus{border-color:var(--dsw-alias-brand-primary)}
.hmos-search::placeholder,.hmos-text-input::placeholder{color:var(--dsw-alias-label-secondary)}
.hmos-app-list{flex:1;min-height:80px;overflow-y:auto;padding:0 8px 8px}
.hmos-app-row{width:100%;display:flex;align-items:center;gap:10px;padding:9px 8px;border:1px solid transparent;border-radius:10px;background:transparent;color:var(--dsw-alias-label-primary);font:inherit;text-align:left;cursor:pointer;margin:1px 0}
.hmos-app-row:hover{background:var(--dsw-alias-bg-layer-2)}
.hmos-app-row[data-selected=true]{background:var(--dsw-alias-bg-layer-2);border-color:var(--dsw-alias-brand-primary)}
.hmos-app-avatar{position:relative;width:38px;height:38px;border-radius:11px;background:var(--dsw-alias-bg-layer-2);color:var(--dsw-alias-brand-primary);display:flex;align-items:center;justify-content:center;font-size:16px;font-weight:650;flex:none;overflow:hidden}
.hmos-app-row[data-selected=true] .hmos-app-avatar{background:var(--dsw-alias-bg-layer-1)}
.hmos-app-avatar-lg{width:32px;height:32px;border-radius:9px;font-size:14px}
.hmos-app-icon{position:absolute;inset:0;width:100%;height:100%;object-fit:cover;border-radius:inherit;display:block;transition:opacity .12s ease}
.hmos-app-copy{min-width:0;flex:1}
.hmos-app-name{font-size:13px;font-weight:550;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.hmos-app-bundle{font-family:ui-monospace,SFMono-Regular,Consolas,monospace;font-size:10px;line-height:16px;color:var(--dsw-alias-label-secondary);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.hmos-kind{font-size:9px;line-height:14px;padding:0 5px;border:1px solid var(--dsw-alias-border-l2);border-radius:5px;color:var(--dsw-alias-label-secondary);flex:none}
.hmos-app-launch{width:26px;height:26px;border:0;border-radius:7px;background:transparent;color:var(--dsw-alias-brand-primary);display:flex;align-items:center;justify-content:center;cursor:pointer;flex:none}
.hmos-app-launch:hover{background:var(--dsw-alias-bg-layer-1)}
.hmos-app-launch:disabled{opacity:.4;cursor:not-allowed}
.hmos-details{flex:none;border-top:1px solid var(--dsw-alias-border-l1);padding:12px 14px 14px;background:var(--dsw-alias-bg-base);max-height:220px;overflow-y:auto}
.hmos-details-head{display:flex;align-items:center;gap:8px;margin-bottom:8px}
.hmos-details-title{flex:1;font-weight:600;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.hmos-detail-row{display:grid;grid-template-columns:82px minmax(0,1fr);gap:8px;font-size:11px;line-height:18px;margin:2px 0}
.hmos-detail-label{color:var(--dsw-alias-label-secondary)}
.hmos-detail-value{font-family:ui-monospace,SFMono-Regular,Consolas,monospace;overflow-wrap:anywhere}
.hmos-details-action{margin-top:10px;width:100%}
.hmos-device-panel{min-width:0;min-height:0;display:flex;flex-direction:column;background:var(--dsw-alias-bg-layer-2)}
.hmos-device-toolbar{min-height:48px;padding:8px 14px;display:flex;align-items:center;gap:8px;border-bottom:1px solid var(--dsw-alias-border-l1);flex:none}
.hmos-status-dot{width:7px;height:7px;border-radius:50%;background:var(--dsw-alias-state-idle-primary);flex:none}
.hmos-status-dot[data-online=true]{background:var(--dsw-alias-state-success-primary)}
.hmos-device-name{font-weight:600;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.hmos-device-meta{font-size:11px;color:var(--dsw-alias-label-secondary);white-space:nowrap}
.hmos-toolbar-spacer{flex:1}
.hmos-screen-wrap{flex:1;min-height:0;position:relative;display:flex;align-items:center;justify-content:center;overflow:hidden;background:var(--dsw-alias-bg-base)}
.hmos-video{width:100%;height:100%;object-fit:contain;display:block;cursor:crosshair;touch-action:none;outline:none}
.hmos-screen-overlay{position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);max-width:calc(100% - 40px);padding:10px 14px;border:1px solid var(--dsw-alias-border-l1);border-radius:10px;background:var(--dsw-alias-bg-overlay);color:var(--dsw-alias-label-primary);font-size:12px;text-align:center;pointer-events:none}
.hmos-empty{height:100%;width:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;text-align:center;padding:32px;gap:10px;color:var(--dsw-alias-label-secondary)}
.hmos-empty-art{width:72px;height:88px;border:2px solid var(--dsw-alias-border-l2);border-radius:18px;display:flex;align-items:center;justify-content:center;color:var(--dsw-alias-brand-primary);margin-bottom:6px}
.hmos-empty-title{font-size:16px;font-weight:600;color:var(--dsw-alias-label-primary)}
.hmos-empty-copy{max-width:400px;font-size:12px;line-height:20px}
.hmos-empty-model{font-family:ui-monospace,SFMono-Regular,Consolas,monospace;font-size:11px;color:var(--dsw-alias-label-secondary)}
.hmos-controls{flex:none;padding:10px 14px 12px;border-top:1px solid var(--dsw-alias-border-l1);background:var(--dsw-alias-bg-layer-1)}
.hmos-control-line{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
.hmos-control-line .hmos-btn{flex:1;min-width:58px;padding:0 8px}
.hmos-control-caption{font-size:11px;color:var(--dsw-alias-label-secondary);margin-bottom:7px;display:flex;justify-content:space-between;gap:12px}
.hmos-input-line{display:flex;gap:8px;margin-top:9px}
.hmos-text-input{flex:1;min-width:0;height:32px;padding:0 10px;border:1px solid var(--dsw-alias-border-l2);border-radius:8px;background:var(--dsw-alias-bg-base);color:var(--dsw-alias-label-primary);font:inherit;font-size:12px;outline:none}
.hmos-text-input:focus{border-color:var(--dsw-alias-brand-primary)}
.hmos-stream-status{font-size:10px;color:var(--dsw-alias-label-secondary);margin-top:7px;min-height:15px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.hmos-stream-status[data-error=true]{color:var(--dsw-alias-state-error-primary)}
.hmos-notice{flex:none;display:flex;align-items:flex-start;gap:10px;padding:9px 16px;border-bottom:1px solid var(--dsw-alias-border-l1);background:var(--dsw-alias-bg-layer-1);color:var(--dsw-alias-label-secondary);font-size:12px}
.hmos-notice[data-error=true]{color:var(--dsw-alias-state-error-primary)}
.hmos-notice-copy{flex:1;min-width:0;overflow-wrap:anywhere}
.hmos-loading{height:100%;display:flex;align-items:center;justify-content:center;gap:8px;padding:24px;color:var(--dsw-alias-label-secondary);font-size:12px;text-align:center}
.hmos-spinner{width:13px;height:13px;border-radius:50%;border:2px solid var(--dsw-alias-border-l2);border-top-color:var(--dsw-alias-brand-primary);animation:hmos-spin .75s linear infinite;flex:none}
.hmos-tap-dot{position:absolute;width:28px;height:28px;border:3px solid var(--dsw-alias-state-success-primary);border-radius:50%;transform:translate(-50%,-50%);pointer-events:none;animation:hmos-blink .8s ease-in-out infinite}
.hmos-tap-dot[data-slow=true]{animation-duration:1.8s}
@keyframes hmos-spin{to{transform:rotate(360deg)}}
@keyframes hmos-blink{0%,100%{opacity:.9}50%{opacity:.25}}
@media(max-width:900px){.hmos-workspace{grid-template-columns:290px minmax(0,1fr)}.hmos-header{padding-left:14px;padding-right:14px}.hmos-device-meta{display:none}.hmos-select{max-width:190px}.hmos-apps-toolbar{padding-left:10px;padding-right:10px}}
@media(max-width:680px){.hmos-workspace{grid-template-columns:42% minmax(0,1fr)}.hmos-title{font-size:16px}.hmos-subtitle{display:none}.hmos-header{gap:8px}.hmos-header-actions .hmos-btn span{display:none}.hmos-select{min-width:110px;max-width:150px}.hmos-app-bundle{display:none}.hmos-app-row{gap:7px}.hmos-app-avatar{width:32px;height:32px}.hmos-controls{padding-left:8px;padding-right:8px}.hmos-control-line .hmos-btn{min-width:46px;font-size:11px}.hmos-control-caption span:last-child{display:none}}
`;

    function errorText(error) {
      return String((error && error.message) || error || 'Unknown error');
    }

    async function request(path, method, args) {
      const response = await fetch(path, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ method, args: args || {} }),
      });
      let payload;
      try {
        payload = await response.json();
      } catch {
        throw new Error('RPC ' + method + ' returned HTTP ' + response.status);
      }
      if (!payload || payload.ok !== true) {
        throw new Error((payload && payload.error) || ('RPC failed: ' + method));
      }
      const result = payload.result;
      if (result && result.ok === false) throw new Error(result.error || ('Operation failed: ' + method));
      return result;
    }

    function hostRpc(method, args) {
      return request(HOST_RPC, method, args);
    }

    function scrcpyRpc(method, args) {
      return request(SCRCPY_RPC, method, args);
    }

    function Icon(props) {
      const size = props.size || 16;
      const common = { fill: 'none', stroke: 'currentColor', strokeWidth: 1.8, strokeLinecap: 'round', strokeLinejoin: 'round' };
      let content;
      switch (props.name) {
        case 'refresh': content = [h('path', { key: 'a', ...common, d: 'M19 8a7 7 0 1 0 1 6' }), h('path', { key: 'b', ...common, d: 'M19 3v5h-5' })]; break;
        case 'search': content = [h('circle', { key: 'a', ...common, cx: 10.5, cy: 10.5, r: 6.5 }), h('path', { key: 'b', ...common, d: 'm16 16 5 5' })]; break;
        case 'play': content = h('path', { key: 'a', fill: 'currentColor', d: 'm9 6 10 6-10 6z' }); break;
        case 'close': content = h('path', { ...common, d: 'm7 7 10 10M17 7 7 17' }); break;
        case 'camera': content = [h('path', { key: 'a', ...common, d: 'M4 8h4l2-3h4l2 3h4v12H4z' }), h('circle', { key: 'b', ...common, cx: 12, cy: 13, r: 3.5 })]; break;
        case 'back': content = h('path', { ...common, d: 'm14 5-7 7 7 7M7 12h12' }); break;
        case 'home': content = h('path', { ...common, d: 'm3 11 9-8 9 8M6 10v10h12V10M10 20v-6h4v6' }); break;
        case 'phone': content = [h('rect', { key: 'a', ...common, x: 6, y: 2, width: 12, height: 20, rx: 3 }), h('path', { key: 'b', ...common, d: 'M10 5h4M11 18h2' })]; break;
        case 'send': content = h('path', { ...common, d: 'm3 3 18 9-18 9 3-9zM6 12h15' }); break;
        case 'apps': content = [h('rect', { key: 'a', ...common, x: 3, y: 3, width: 6, height: 6, rx: 1 }), h('rect', { key: 'b', ...common, x: 15, y: 3, width: 6, height: 6, rx: 1 }), h('rect', { key: 'c', ...common, x: 3, y: 15, width: 6, height: 6, rx: 1 }), h('rect', { key: 'd', ...common, x: 15, y: 15, width: 6, height: 6, rx: 1 })]; break;
        default: content = h('circle', { ...common, cx: 12, cy: 12, r: 8 });
      }
      return h('svg', { width: size, height: size, viewBox: '0 0 24 24', 'aria-hidden': true, style: { display: 'block', flex: 'none' } }, content);
    }

    function PanelIcon(props) {
      const size = props.size || 18;
      return h('svg', { width: size, height: size, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', strokeWidth: 1.7, strokeLinecap: 'round', strokeLinejoin: 'round', 'aria-hidden': true },
        h('rect', { x: 6, y: 2, width: 12, height: 20, rx: 3 }),
        h('path', { d: 'M10 5h4M11 19h2' }),
        h('rect', { x: 9, y: 8, width: 2.5, height: 2.5, rx: .5, fill: 'currentColor', stroke: 'none' }),
        h('rect', { x: 13, y: 8, width: 2.5, height: 2.5, rx: .5, fill: 'currentColor', stroke: 'none', opacity: .65 }),
        h('rect', { x: 9, y: 12, width: 2.5, height: 2.5, rx: .5, fill: 'currentColor', stroke: 'none', opacity: .65 }),
        h('rect', { x: 13, y: 12, width: 2.5, height: 2.5, rx: .5, fill: 'currentColor', stroke: 'none' }));
    }

    function Spinner() {
      return h('span', { className: 'hmos-spinner', 'aria-hidden': true });
    }

    function AppIcon(props) {
      const [loaded, setLoaded] = React.useState(false);
      const [failed, setFailed] = React.useState(false);
      React.useEffect(() => { setLoaded(false); setFailed(false); }, [props.sn, props.bundleName]);
      const label = String(props.label || props.bundleName || '?');
      const initial = label.trim().slice(0, 1).toUpperCase() || '?';
      const className = 'hmos-app-avatar' + (props.large ? ' hmos-app-avatar-lg' : '');
      if (failed || !props.sn || !props.bundleName || (props.kind && props.kind !== 'user')) {
        return h('div', { className }, initial);
      }
      const src = '/harmony-workbench/icon?sn=' + encodeURIComponent(props.sn) + '&bundleName=' + encodeURIComponent(props.bundleName);
      return h('div', { className },
        !loaded ? initial : null,
        h('img', {
          className: 'hmos-app-icon',
          src,
          alt: '',
          loading: 'lazy',
          decoding: 'async',
          referrerPolicy: 'no-referrer',
          style: { opacity: loaded ? 1 : 0 },
          onLoad: () => setLoaded(true),
          onError: () => setFailed(true),
        }));
    }

    function Notice(props) {
      return h('div', { className: 'hmos-notice', 'data-error': !!props.error, role: props.error ? 'alert' : 'status' },
        h('div', { className: 'hmos-notice-copy' }, props.children),
        h('button', { className: 'hmos-icon-btn', title: props.t('clearNotice'), 'aria-label': props.t('clearNotice'), onClick: props.onClose }, h(Icon, { name: 'close', size: 14 })));
    }

    // Parse the encoded dimensions from an Annex-B SPS. The sidecar protocol and
    // SPS-change handling follow the installed MIT-licensed scrcpy core.
    function spsDimensions(u8) {
      try {
        let spsStart = -1;
        let spsEnd = -1;
        for (let i = 0; i + 3 < u8.length; i++) {
          let nalAt = -1;
          if (u8[i] === 0 && u8[i + 1] === 0 && u8[i + 2] === 1) nalAt = i + 3;
          else if (i + 4 < u8.length && u8[i] === 0 && u8[i + 1] === 0 && u8[i + 2] === 0 && u8[i + 3] === 1) nalAt = i + 4;
          if (nalAt < 0 || nalAt >= u8.length) continue;
          if ((u8[nalAt] & 31) === 7) { spsStart = nalAt; spsEnd = u8.length; }
          else if (spsStart >= 0) { spsEnd = i; break; }
        }
        if (spsStart < 0) return null;
        const raw = [];
        for (let i = spsStart + 1; i < spsEnd; i++) {
          if (i + 2 < spsEnd && u8[i] === 0 && u8[i + 1] === 0 && u8[i + 2] === 3) { raw.push(0, 0); i += 2; }
          else raw.push(u8[i]);
        }
        const bytes = Uint8Array.from(raw);
        let pos = 0;
        const u = (n) => { let v = 0; for (let i = 0; i < n; i++) { const bit = (bytes[pos >> 3] >> (7 - (pos & 7))) & 1; v = (v << 1) | bit; pos++; } return v; };
        const ue = () => { let z = 0; while (pos < bytes.length * 8 && u(1) === 0) z++; return z === 0 ? 0 : (1 << z) - 1 + u(z); };
        const se = () => { const k = ue(); return (k & 1) ? (k + 1) >> 1 : -(k >> 1); };
        const profile = u(8); u(8); u(8); ue();
        const highProfiles = { 100: 1, 110: 1, 122: 1, 244: 1, 44: 1, 83: 1, 86: 1, 118: 1, 128: 1, 138: 1, 139: 1, 134: 1, 135: 1 };
        let chroma = 1;
        if (highProfiles[profile]) {
          chroma = ue(); if (chroma === 3) u(1); ue(); ue(); u(1);
          if (u(1)) {
            const count = chroma !== 3 ? 8 : 12;
            for (let i = 0; i < count; i++) {
              if (u(1)) {
                const size = i < 6 ? 16 : 64;
                let last = 8; let next = 8;
                for (let j = 0; j < size; j++) { if (next !== 0) next = (last + se() + 256) % 256; last = next === 0 ? last : next; }
              }
            }
          }
        }
        ue();
        const poc = ue();
        if (poc === 0) ue();
        else if (poc === 1) { u(1); se(); se(); const count = ue(); for (let i = 0; i < count; i++) se(); }
        ue(); u(1);
        const widthMbs = ue() + 1;
        const heightMap = ue() + 1;
        const frameOnly = u(1);
        if (!frameOnly) u(1);
        u(1);
        let left = 0; let right = 0; let top = 0; let bottom = 0;
        if (u(1)) { left = ue(); right = ue(); top = ue(); bottom = ue(); }
        const subW = chroma === 3 ? 1 : 2;
        const subH = chroma === 1 ? 2 : 1;
        return (widthMbs * 16 - (left + right) * subW) + 'x' + ((2 - frameOnly) * heightMap * 16 - (top + bottom) * subH);
      } catch {
        return null;
      }
    }

    function DeviceScreen(props) {
      const { sn, port, frameRate, t } = props;
      const videoRef = React.useRef(null);
      const wrapRef = React.useRef(null);
      const wsRef = React.useRef(null);
      const muxerRef = React.useRef(null);
      const deviceSizeRef = React.useRef(null);
      const trackDimsRef = React.useRef('');
      const pendingFramesRef = React.useRef(null);
      const flushTimerRef = React.useRef(null);
      const draggingRef = React.useRef(false);
      const framesRef = React.useRef(0);
      const bytesRef = React.useRef(0);
      const lastFrameRef = React.useRef(0);
      const [ready, setReady] = React.useState(false);
      const [status, setStatus] = React.useState('connecting');
      const [error, setError] = React.useState('');
      const [stats, setStats] = React.useState({ frames: 0, bytes: 0 });
      const [idle, setIdle] = React.useState(0);
      const [preview, setPreview] = React.useState(null);
      const [text, setText] = React.useState('');
      const [typing, setTyping] = React.useState(false);
      const [capturing, setCapturing] = React.useState(false);
      const [actionNotice, setActionNotice] = React.useState('');

      function sendCmd(value) {
        const ws = wsRef.current;
        if (!ws || ws.readyState !== 1) return;
        try { ws.send(JSON.stringify(value)); } catch { /* connection callbacks report the failure */ }
      }

      function sendGesture(gesture) {
        if (!gesture || (gesture.sn && gesture.sn !== sn)) return;
        if (gesture.kind === 'key') { sendCmd({ type: 'key', name: gesture.key }); return; }
        const size = deviceSizeRef.current;
        if (!size) return;
        const x = Math.max(0, Math.min(size.w - 1, Math.round(Number(gesture.fx) * (size.w - 1))));
        const y = Math.max(0, Math.min(size.h - 1, Math.round(Number(gesture.fy) * (size.h - 1))));
        sendCmd({ type: 'touch', event: 'down', x, y });
        const hold = gesture.kind === 'longpress' ? Math.max(100, Math.min(10000, Number(gesture.holdMs) || 2000)) : 40;
        window.setTimeout(() => sendCmd({ type: 'touch', event: 'up', x, y }), hold);
      }

      React.useEffect(() => {
        let disposed = false;
        let statsTimer = null;
        let gestureTimer = null;
        setReady(false);
        setStatus('connecting');
        setError('');
        framesRef.current = 0;
        bytesRef.current = 0;
        lastFrameRef.current = 0;
        trackDimsRef.current = '';
        deviceSizeRef.current = null;

        function flushPending() {
          const queue = pendingFramesRef.current;
          pendingFramesRef.current = null;
          if (!queue || !queue.length || !muxerRef.current) return;
          for (const frame of queue) {
            try { muxerRef.current.feed({ video: frame }); } catch (err) { if (!disposed) setError(errorText(err)); }
          }
        }

        async function initialize() {
          try {
            let Muxer = window.JMuxer;
            if (!Muxer) {
              const source = await scrcpyRpc('jmuxer:source', {});
              if (source && source.source) (0, eval)(source.source);
              Muxer = window.JMuxer;
            }
            if (!Muxer) throw new Error('JMuxer is unavailable');
            if (disposed) return;

            function resetMuxer() {
              if (muxerRef.current) {
                try { muxerRef.current.reset(); } catch { /* already disposed */ }
                try { muxerRef.current.destroy(); } catch { /* older JMuxer */ }
              }
              muxerRef.current = new Muxer({
                node: videoRef.current,
                mode: 'video',
                flushingTime: 0,
                fps: Number(frameRate) > 0 ? Number(frameRate) : 30,
                onError(err) { if (!disposed) setError(errorText(err)); },
              });
            }

            resetMuxer();
            const ws = new WebSocket('ws://127.0.0.1:' + port + '/');
            ws.binaryType = 'arraybuffer';
            wsRef.current = ws;
            ws.onopen = () => {
              if (disposed) return;
              setReady(true);
              ws.send(JSON.stringify({ type: 'size' }));
              ws.send(JSON.stringify({ type: 'screen', mode: 'video' }));
            };
            ws.onmessage = (event) => {
              if (disposed) return;
              if (typeof event.data === 'string') {
                try {
                  const message = JSON.parse(event.data);
                  if (message.msg === 'size' && message.data) {
                    const parts = String(message.data).split('x');
                    if (parts.length === 2) {
                      const w = parseInt(parts[0], 10);
                      const height = parseInt(parts[1], 10);
                      if (w > 0 && height > 0) deviceSizeRef.current = { w, h: height };
                    }
                  } else if (message.ok === false) {
                    setError(String(message.error || message.msg || t('streamError')));
                  }
                } catch { /* non-JSON diagnostics do not affect playback */ }
                return;
              }
              if (!(event.data instanceof ArrayBuffer)) return;
              const frame = new Uint8Array(event.data);
              framesRef.current += 1;
              bytesRef.current += event.data.byteLength;
              lastFrameRef.current = Date.now();
              setStatus('playing');
              const dims = spsDimensions(frame);
              if (dims && dims !== trackDimsRef.current) {
                trackDimsRef.current = dims;
                resetMuxer();
                pendingFramesRef.current = [frame];
                if (flushTimerRef.current) window.clearTimeout(flushTimerRef.current);
                flushTimerRef.current = window.setTimeout(flushPending, 300);
                try { ws.send(JSON.stringify({ type: 'size' })); } catch { /* resizing is best effort */ }
                return;
              }
              if (pendingFramesRef.current) { pendingFramesRef.current.push(frame); return; }
              try { muxerRef.current.feed({ video: frame }); } catch (err) { setError(errorText(err)); }
            };
            ws.onclose = () => { if (!disposed) { setReady(false); setStatus('closed'); } };
            ws.onerror = () => { if (!disposed) { setReady(false); setStatus('error'); } };

            scrcpyRpc('device:focus', { sn }).catch(() => {});
            statsTimer = window.setInterval(() => {
              if (disposed) return;
              setStats((previous) => previous.frames === framesRef.current && previous.bytes === bytesRef.current ? previous : { frames: framesRef.current, bytes: bytesRef.current });
              setIdle(lastFrameRef.current ? Math.round((Date.now() - lastFrameRef.current) / 1000) : 0);
              try {
                const video = videoRef.current;
                if (video && video.buffered && video.buffered.length) {
                  const end = video.buffered.end(video.buffered.length - 1);
                  const lag = end - video.currentTime;
                  if (lag > 2.5) video.currentTime = Math.max(0, end - .15);
                  else if (video.currentTime > end + .05) video.currentTime = Math.max(video.buffered.start(0), end - .1);
                }
              } catch { /* MSE is still initializing */ }
            }, 500);
            gestureTimer = window.setInterval(() => {
              if (disposed) return;
              scrcpyRpc('ctl:preview', {}).then((result) => {
                if (!disposed) setPreview(result && result.preview && result.preview.sn === sn ? result.preview : null);
              }).catch(() => {});
              scrcpyRpc('ctl:dequeue', {}).then((result) => {
                if (!disposed && result && result.gesture) sendGesture(result.gesture);
              }).catch(() => {});
            }, 700);
          } catch (err) {
            if (!disposed) { setStatus('error'); setError(errorText(err)); }
          }
        }

        initialize();
        return () => {
          disposed = true;
          if (statsTimer) window.clearInterval(statsTimer);
          if (gestureTimer) window.clearInterval(gestureTimer);
          if (flushTimerRef.current) window.clearTimeout(flushTimerRef.current);
          pendingFramesRef.current = null;
          try { if (wsRef.current) wsRef.current.close(); } catch { /* already closed */ }
          wsRef.current = null;
          if (muxerRef.current) {
            try { muxerRef.current.reset(); } catch { /* no-op */ }
            try { muxerRef.current.destroy(); } catch { /* no-op */ }
            muxerRef.current = null;
          }
          scrcpyRpc('device:focus', {}).catch(() => {});
        };
      }, [sn, port, frameRate]);

      function sendTouch(eventName, event) {
        const video = videoRef.current;
        if (!video) return;
        const rect = video.getBoundingClientRect();
        const videoW = video.videoWidth || 1;
        const videoH = video.videoHeight || 1;
        const scale = Math.min(rect.width / videoW, rect.height / videoH);
        const drawW = videoW * scale;
        const drawH = videoH * scale;
        const offX = (rect.width - drawW) / 2;
        const offY = (rect.height - drawH) / 2;
        const localX = event.clientX - rect.left;
        const localY = event.clientY - rect.top;
        if (localX < offX || localX > offX + drawW || localY < offY || localY > offY + drawH) return;
        const size = deviceSizeRef.current || { w: videoW, h: videoH };
        const x = Math.max(0, Math.min(size.w - 1, Math.floor((localX - offX) * size.w / drawW)));
        const y = Math.max(0, Math.min(size.h - 1, Math.floor((localY - offY) * size.h / drawH)));
        sendCmd({ type: 'touch', event: eventName, x, y });
      }

      function previewPosition() {
        const wrap = wrapRef.current;
        const video = videoRef.current;
        if (!preview || !wrap || !video || preview.fx === undefined || preview.fy === undefined) return null;
        const wr = wrap.getBoundingClientRect();
        const rect = video.getBoundingClientRect();
        const videoW = video.videoWidth || 1;
        const videoH = video.videoHeight || 1;
        const scale = Math.min(rect.width / videoW, rect.height / videoH);
        const drawW = videoW * scale;
        const drawH = videoH * scale;
        return {
          left: (rect.left - wr.left) + (rect.width - drawW) / 2 + Number(preview.fx) * drawW,
          top: (rect.top - wr.top) + (rect.height - drawH) / 2 + Number(preview.fy) * drawH,
        };
      }

      async function inputText() {
        const value = text.trim();
        if (!value || typing) return;
        setTyping(true);
        setActionNotice('');
        try {
          await scrcpyRpc('ctl:input', { sn, text: value });
          setText('');
        } catch (err) {
          setActionNotice(errorText(err));
        } finally {
          setTyping(false);
        }
      }

      async function capture() {
        if (capturing) return;
        setCapturing(true);
        setActionNotice('');
        try {
          const result = await scrcpyRpc('shot:capture', { sn });
          const mediaType = result.mediaType || 'image/jpeg';
          const link = document.createElement('a');
          link.href = 'data:' + mediaType + ';base64,' + result.base64;
          link.download = 'harmony-' + sn.replace(/[^A-Za-z0-9_.-]+/g, '_') + '-' + Date.now() + (mediaType === 'image/png' ? '.png' : '.jpeg');
          link.click();
          setActionNotice(t('shotSaved'));
        } catch (err) {
          setActionNotice(errorText(err));
        } finally {
          setCapturing(false);
        }
      }

      const keys = [
        { name: 'back', label: t('back'), icon: 'back' },
        { name: 'home', label: t('home'), icon: 'home' },
        { name: 'volumeUp', label: t('volumeUp') },
        { name: 'volumeDown', label: t('volumeDown') },
        { name: 'power', label: t('power') },
      ];
      const waiting = stats.frames === 0 && status !== 'error' && status !== 'closed';
      const statusText = error || actionNotice || (status === 'closed' ? t('streamClosed') : status === 'error' ? t('streamError') : t('frames', { frames: stats.frames, mb: (stats.bytes / 1048576).toFixed(1) }) + (idle >= 5 ? ' · ' + t('idleSeconds', { seconds: idle }) : ''));
      const dot = previewPosition();

      return h(React.Fragment, null,
        h('div', { className: 'hmos-screen-wrap', ref: wrapRef },
          h('video', {
            ref: videoRef,
            className: 'hmos-video',
            autoPlay: true,
            muted: true,
            playsInline: true,
            tabIndex: 0,
            'aria-label': t('live'),
            onPointerDown(event) {
              if (event.button !== 0) return;
              event.preventDefault();
              draggingRef.current = true;
              try { event.currentTarget.setPointerCapture(event.pointerId); } catch { /* optional */ }
              sendTouch('down', event);
            },
            onPointerMove(event) { if (draggingRef.current) sendTouch('move', event); },
            onPointerUp(event) { if (draggingRef.current) { draggingRef.current = false; sendTouch('up', event); } },
            onPointerCancel(event) { if (draggingRef.current) { draggingRef.current = false; sendTouch('up', event); } },
          }),
          waiting ? h('div', { className: 'hmos-screen-overlay' }, h('div', null, t('screenWait')), h('div', null, t('screenSwipe'))) : null,
          status === 'closed' || status === 'error' ? h('div', { className: 'hmos-screen-overlay' }, error || t(status === 'closed' ? 'streamClosed' : 'streamError')) : null,
          dot ? h('div', { className: 'hmos-tap-dot', 'data-slow': preview.kind === 'longpress', style: dot }) : null),
        h('div', { className: 'hmos-controls' },
          h('div', { className: 'hmos-control-caption' }, h('span', null, t('controls')), h('span', null, t('touchHint'))),
          h('div', { className: 'hmos-control-line' },
            keys.map((key) => h('button', { key: key.name, className: 'hmos-btn', disabled: !ready, onClick: () => sendCmd({ type: 'key', name: key.name }) }, key.icon ? h(Icon, { name: key.icon, size: 14 }) : null, key.label)),
            h('button', { className: 'hmos-btn', disabled: capturing, onClick: capture }, h(Icon, { name: 'camera', size: 14 }), capturing ? t('shotSaving') : t('screenshot'))),
          h('div', { className: 'hmos-input-line' },
            h('input', {
              className: 'hmos-text-input',
              value: text,
              maxLength: 2000,
              placeholder: t('inputPlaceholder'),
              'aria-label': t('inputLabel'),
              onChange: (event) => setText(event.target.value),
              onKeyDown: (event) => { if (event.key === 'Enter' && !event.nativeEvent.isComposing) inputText(); },
            }),
            h('button', { className: 'hmos-btn hmos-btn-primary', disabled: !text.trim() || typing, onClick: inputText }, h(Icon, { name: 'send', size: 14 }), typing ? t('loading') : t('send'))),
          h('div', { className: 'hmos-stream-status', 'data-error': !!(error || (actionNotice && actionNotice !== t('shotSaved'))), title: statusText }, statusText)));
    }

    const remembered = { selectedSn: '', sessions: {} };

    function Workbench(props) {
      const t = props.t;
      const [devices, setDevices] = React.useState([]);
      const [selectedSn, setSelectedSn] = React.useState(remembered.selectedSn || '');
      const [devicesLoading, setDevicesLoading] = React.useState(true);
      const [coreAvailable, setCoreAvailable] = React.useState(true);
      const [sessions, setSessions] = React.useState(remembered.sessions || {});
      const [connecting, setConnecting] = React.useState(false);
      const [apps, setApps] = React.useState([]);
      const [appsLoading, setAppsLoading] = React.useState(false);
      const [appsNonce, setAppsNonce] = React.useState(0);
      const [appFilter, setAppFilter] = React.useState('user');
      const [query, setQuery] = React.useState('');
      const [selectedBundle, setSelectedBundle] = React.useState('');
      const [details, setDetails] = React.useState(null);
      const [detailsLoading, setDetailsLoading] = React.useState(false);
      const [busyApp, setBusyApp] = React.useState('');
      const [notice, setNotice] = React.useState('');
      const [error, setError] = React.useState('');
      const mountedRef = React.useRef(true);
      const detailsRequestRef = React.useRef(0);

      React.useEffect(() => {
        mountedRef.current = true;
        return () => {
          mountedRef.current = false;
          remembered.selectedSn = selectedSn;
          remembered.sessions = sessions;
        };
      }, [selectedSn, sessions]);

      async function refreshDevices() {
        setDevicesLoading(true);
        setError('');
        let hostResult = null;
        let coreResult = null;
        let hostFailure = '';
        try {
          hostResult = await hostRpc('devices:list', {});
        } catch (err) {
          hostFailure = errorText(err);
        }
        try {
          coreResult = await scrcpyRpc('devices:list', {});
          if (mountedRef.current) setCoreAvailable(true);
        } catch {
          if (mountedRef.current) setCoreAvailable(false);
        }
        if (!mountedRef.current) return;
        const providers = {};
        for (const provider of (coreResult && coreResult.providers) || []) providers[provider.id] = provider;
        const coreDevices = {};
        for (const device of (coreResult && coreResult.devices) || []) {
          coreDevices[device.sn] = { ...device, caps: (providers[device.providerId] && providers[device.providerId].capabilities) || {} };
        }
        let merged;
        if (hostResult && Array.isArray(hostResult.devices)) {
          merged = hostResult.devices.map((device) => {
            const core = coreDevices[device.sn] || {};
            return { ...core, ...device, caps: core.caps || {}, providerId: core.providerId, streaming: !!core.streaming, name: device.name || core.name || device.sn };
          });
        } else {
          merged = Object.values(coreDevices);
        }
        setDevices(merged);
        setSelectedSn((current) => merged.some((device) => device.sn === current) ? current : ((merged[0] && merged[0].sn) || ''));
        if (hostFailure && !merged.length) setError(hostFailure);
        setDevicesLoading(false);
      }

      React.useEffect(() => { refreshDevices(); }, []);

      React.useEffect(() => {
        let active = true;
        setSelectedBundle('');
        setDetails(null);
        setQuery('');
        if (!selectedSn) { setApps([]); return () => { active = false; }; }
        setAppsLoading(true);
        hostRpc('apps:list', { sn: selectedSn, includeSystem: appFilter === 'all' })
          .then((result) => { if (active) setApps(Array.isArray(result.apps) ? result.apps : []); })
          .catch((err) => { if (active) { setApps([]); setError(errorText(err)); } })
          .finally(() => { if (active) setAppsLoading(false); });
        return () => { active = false; };
      }, [selectedSn, appFilter, appsNonce]);

      const selectedDevice = devices.find((device) => device.sn === selectedSn) || null;
      const session = selectedSn ? sessions[selectedSn] : null;
      const normalizedQuery = query.trim().toLowerCase();
      const filteredApps = normalizedQuery ? apps.filter((app) => String(app.label || '').toLowerCase().includes(normalizedQuery) || String(app.bundleName || '').toLowerCase().includes(normalizedQuery)) : apps;
      const selectedListApp = apps.find((app) => app.bundleName === selectedBundle) || null;

      async function connectDisplay() {
        if (!selectedSn || connecting) return;
        setConnecting(true);
        setError('');
        setNotice('');
        try {
          const result = await scrcpyRpc('device:connect', { sn: selectedSn });
          const next = { ...result, sn: selectedSn, caps: (selectedDevice && selectedDevice.caps) || {} };
          setSessions((current) => ({ ...current, [selectedSn]: next }));
          setDevices((current) => current.map((device) => device.sn === selectedSn ? { ...device, streaming: true } : device));
        } catch (err) {
          setError(errorText(err));
        } finally {
          if (mountedRef.current) setConnecting(false);
        }
      }

      async function disconnectDisplay() {
        if (!selectedSn) return;
        setError('');
        try {
          await scrcpyRpc('device:disconnect', { sn: selectedSn });
          setSessions((current) => { const next = { ...current }; delete next[selectedSn]; return next; });
          setDevices((current) => current.map((device) => device.sn === selectedSn ? { ...device, streaming: false } : device));
        } catch (err) {
          setError(errorText(err));
        }
      }

      async function showDetails(bundleName) {
        setSelectedBundle(bundleName);
        setDetails(null);
        if (!selectedSn) return;
        const requestId = ++detailsRequestRef.current;
        setDetailsLoading(true);
        try {
          const result = await hostRpc('apps:details', { sn: selectedSn, bundleName });
          if (requestId === detailsRequestRef.current) setDetails(result.app || null);
        } catch (err) {
          if (requestId === detailsRequestRef.current) setError(t('detailsFailed') + ': ' + errorText(err));
        } finally {
          if (requestId === detailsRequestRef.current) setDetailsLoading(false);
        }
      }

      async function launchApp(bundleName, label) {
        if (!selectedSn || busyApp) return;
        setBusyApp(bundleName);
        setError('');
        setNotice('');
        try {
          await hostRpc('apps:launch', { sn: selectedSn, bundleName });
          setNotice(t('launched', { name: label || bundleName }) + (session ? '' : ' · ' + t('launchHint')));
        } catch (err) {
          setError(errorText(err));
        } finally {
          if (mountedRef.current) setBusyApp('');
        }
      }

      function deviceLabel(device) {
        if (!device) return t('selectDevice');
        const name = device.name && device.name !== device.sn ? device.name : (device.model || device.sn);
        return name + ' · ' + device.sn;
      }

      const appDetails = details || selectedListApp;
      const scaleText = session && session.scale ? (Number(session.scale) === 1 ? t('native') : '1/' + session.scale) : '';

      return h('div', { className: 'hmos-root' },
        h('style', null, CSS),
        h('header', { className: 'hmos-header' },
          h('div', { className: 'hmos-heading' }, h('div', { className: 'hmos-title' }, t('title')), h('div', { className: 'hmos-subtitle' }, t('subtitle'))),
          h('div', { className: 'hmos-header-actions' },
            h('select', {
              className: 'hmos-select',
              value: selectedSn,
              disabled: !devices.length || devicesLoading,
              title: t('selectDevice'),
              'aria-label': t('selectDevice'),
              onChange: (event) => { setSelectedSn(event.target.value); setNotice(''); setError(''); },
            }, devices.length ? devices.map((device) => h('option', { key: device.sn, value: device.sn }, deviceLabel(device))) : h('option', { value: '' }, t('noDevice'))),
            h('button', { className: 'hmos-btn', disabled: devicesLoading, onClick: refreshDevices }, devicesLoading ? h(Spinner) : h(Icon, { name: 'refresh', size: 14 }), h('span', null, devicesLoading ? t('refreshing') : t('refresh'))))),
        notice ? h(Notice, { t, onClose: () => setNotice('') }, notice) : null,
        error ? h(Notice, { t, error: true, onClose: () => setError('') }, error) : null,
        h('div', { className: 'hmos-workspace' },
          h('aside', { className: 'hmos-apps-panel' },
            h('div', { className: 'hmos-apps-toolbar' },
              h('div', { className: 'hmos-section-line' },
                h('div', null, h('span', { className: 'hmos-section-title' }, appFilter === 'all' ? t('allApps') : t('userApps')), ' ', h('span', { className: 'hmos-count' }, t('appsCount', { count: filteredApps.length }))),
                h('button', { className: 'hmos-icon-btn', title: t('refreshApps'), 'aria-label': t('refreshApps'), disabled: !selectedSn || appsLoading, onClick: () => setAppsNonce((value) => value + 1) }, appsLoading ? h(Spinner) : h(Icon, { name: 'refresh', size: 14 }))),
              h('div', { className: 'hmos-segment' },
                h('button', { className: 'hmos-segment-btn', 'data-active': appFilter === 'user', onClick: () => setAppFilter('user') }, t('userApps')),
                h('button', { className: 'hmos-segment-btn', 'data-active': appFilter === 'all', onClick: () => setAppFilter('all') }, t('allApps'))),
              h('div', { className: 'hmos-search-wrap' }, h('span', { className: 'hmos-search-icon' }, h(Icon, { name: 'search', size: 14 })), h('input', { className: 'hmos-search', value: query, placeholder: t('searchApps'), onChange: (event) => setQuery(event.target.value) }))),
            h('div', { className: 'hmos-app-list' },
              appsLoading ? h('div', { className: 'hmos-loading' }, h(Spinner), t('loadingApps')) :
                !selectedSn ? h('div', { className: 'hmos-loading' }, t('noDevice')) :
                  !filteredApps.length ? h('div', { className: 'hmos-loading' }, h('div', null, h('div', null, t('emptyApps')), h('div', null, t('emptyAppsHint')))) :
                    filteredApps.map((app) => h('div', {
                      key: app.bundleName,
                      className: 'hmos-app-row',
                      role: 'button',
                      tabIndex: 0,
                      'data-selected': selectedBundle === app.bundleName,
                      onClick: () => showDetails(app.bundleName),
                      onKeyDown: (event) => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); showDetails(app.bundleName); } },
                    },
                      h(AppIcon, { sn: selectedSn, bundleName: app.bundleName, label: app.label, kind: app.kind }),
                      h('div', { className: 'hmos-app-copy' }, h('div', { className: 'hmos-app-name', title: app.label || app.bundleName }, app.label || app.bundleName), h('div', { className: 'hmos-app-bundle', title: app.bundleName }, app.bundleName)),
                      app.kind === 'system' ? h('span', { className: 'hmos-kind' }, t('systemApp')) : app.kind === 'atomic' ? h('span', { className: 'hmos-kind' }, t('atomicApp')) : null,
                      h('button', { className: 'hmos-app-launch', title: t('launch') + ' · ' + (app.label || app.bundleName), 'aria-label': t('launch') + ' ' + (app.label || app.bundleName), disabled: !!busyApp, onClick: (event) => { event.stopPropagation(); launchApp(app.bundleName, app.label); } }, busyApp === app.bundleName ? h(Spinner) : h(Icon, { name: 'play', size: 13 }))))),
            h('div', { className: 'hmos-details' },
              h('div', { className: 'hmos-details-head' }, appDetails ? h(AppIcon, { sn: selectedSn, bundleName: appDetails.bundleName, label: appDetails.label, kind: appDetails.kind, large: true }) : h(Icon, { name: 'apps', size: 15 }), h('div', { className: 'hmos-details-title' }, appDetails ? (appDetails.label || appDetails.bundleName) : t('noAppSelected'))),
              detailsLoading ? h('div', { className: 'hmos-loading' }, h(Spinner), t('loading')) : appDetails ? h(React.Fragment, null,
                h('div', { className: 'hmos-detail-row' }, h('span', { className: 'hmos-detail-label' }, t('bundle')), h('span', { className: 'hmos-detail-value' }, appDetails.bundleName)),
                appDetails.versionName ? h('div', { className: 'hmos-detail-row' }, h('span', { className: 'hmos-detail-label' }, t('version')), h('span', { className: 'hmos-detail-value' }, appDetails.versionName)) : null,
                appDetails.abilityName ? h('div', { className: 'hmos-detail-row' }, h('span', { className: 'hmos-detail-label' }, t('ability')), h('span', { className: 'hmos-detail-value' }, appDetails.abilityName)) : null,
                h('button', { className: 'hmos-btn hmos-btn-primary hmos-details-action', disabled: !!busyApp, onClick: () => launchApp(appDetails.bundleName, appDetails.label) }, h(Icon, { name: 'play', size: 13 }), busyApp === appDetails.bundleName ? t('launching') : t('launch'))) : null)),
          h('main', { className: 'hmos-device-panel' },
            h('div', { className: 'hmos-device-toolbar' },
              h('span', { className: 'hmos-status-dot', 'data-online': !!selectedDevice }),
              h('span', { className: 'hmos-device-name' }, selectedDevice ? (selectedDevice.name || selectedDevice.model || selectedDevice.sn) : t('noDevice')),
              selectedDevice ? h('span', { className: 'hmos-device-meta' }, (selectedDevice.transport && String(selectedDevice.transport).toUpperCase().includes('TCP')) || selectedDevice.wireless ? t('wireless') : t('wired')) : null,
              h('span', { className: 'hmos-toolbar-spacer' }),
              session ? h('span', { className: 'hmos-device-meta' }, t('live') + (scaleText ? ' · ' + scaleText : '')) : null,
              session ? h('button', { className: 'hmos-btn', onClick: disconnectDisplay }, t('disconnect')) : h('button', { className: 'hmos-btn hmos-btn-primary', disabled: !selectedDevice || connecting || !coreAvailable, onClick: connectDisplay }, connecting ? h(Spinner) : null, connecting ? t('connecting') : t('connect'))),
            !selectedDevice ? h('div', { className: 'hmos-empty' },
              h('div', { className: 'hmos-empty-art' }, h(Icon, { name: 'phone', size: 34 })),
              h('div', { className: 'hmos-empty-title' }, devicesLoading ? t('loading') : t('noDevice')),
              h('div', { className: 'hmos-empty-copy' }, t('noDeviceHint'))) :
              session ? h(DeviceScreen, { ...session, t }) :
                h('div', { className: 'hmos-empty' },
                  h('div', { className: 'hmos-empty-art' }, h(Icon, { name: 'phone', size: 34 })),
                  h('div', { className: 'hmos-empty-title' }, selectedDevice.name || selectedDevice.model || t('notMirroring')),
                  h('div', { className: 'hmos-empty-model' }, [selectedDevice.model, selectedDevice.version, selectedDevice.sn].filter(Boolean).join(' · ')),
                  h('div', { className: 'hmos-empty-copy' }, coreAvailable ? t('connectHint') : t('coreMissing')),
                  h('button', { className: 'hmos-btn hmos-btn-primary', disabled: connecting || !coreAvailable, onClick: connectDisplay }, connecting ? h(Spinner) : h(Icon, { name: 'play', size: 13 }), connecting ? t('connecting') : t('connect'))))));
    }

    return {
      inject: ['slots', 'locale'],
      apply(ctx) {
        ctx.effect(() => ctx.locale.register(NS, { zh, en }), 'harmony-workbench: dictionaries');
        const t = ctx.locale.bind(NS);
        ctx.slots.inject('sidebar.panellist', () => ctx.slots.register({
          name: 'sidebar.panellist',
          id: PANEL_ID,
          order: 20,
          label: () => t('panel'),
        }, PanelIcon));
        ctx.slots.inject('main', () => ctx.slots.register({
          name: 'main',
          key: PANEL_ID,
        }, () => h(Workbench, { t })));
      },
    };
  },
});
