window.__ModuleLoader__.load({
  id: '@local/harmony-workbench',
  factory(require) {
    const React = require('react');
    const h = React.createElement;
    const NS = 'harmony-workbench';
    const PANEL_ID = 'harmony-workbench';
    const HOST_RPC = '/harmony-workbench/rpc';
    const MIRROR_NS = 'harmony-workbench:window';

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
      coreMissing: '内置投屏环境未就绪（找不到 hdc）。应用管理仍可正常使用。',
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
      dragHint: '按住顶部标题栏可拖动工作台窗口',
      openWindow: '打开工作台浮窗',
      closeWindow: '收起浮窗',
      launcherTitle: '鸿蒙工作台',
      launcherCopy: '工作台已作为可缩放浮窗打开。拖住顶部标题栏移动，拖边角调整大小；左上角的 DeepSeek 菜单保持可见。',
      backToChat: '返回对话',
      resetPosition: '回到默认位置',
      apps: '应用列表',
      hideApps: '收起应用列表',
      resizeHint: '拖动边角调整窗口大小',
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
      coreMissing: 'Built-in mirroring is unavailable (hdc not found). App management still works.',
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
      dragHint: 'Drag the title bar to move the workbench window',
      openWindow: 'Open workbench window',
      closeWindow: 'Close window',
      launcherTitle: 'HarmonyOS Workbench',
      launcherCopy: 'The workbench is open as a resizable window. Drag its title bar to move it, or an edge/corner to resize; the DeepSeek menu in the top-left stays visible.',
      backToChat: 'Back to chat',
      resetPosition: 'Reset position',
      apps: 'Apps',
      hideApps: 'Hide apps',
      resizeHint: 'Drag an edge or corner to resize',
    };

    const CSS = `
.hmos-root{height:100%;min-height:0;display:flex;flex-direction:column;background:var(--dsw-alias-bg-base);color:var(--dsw-alias-label-primary);font-size:13px;line-height:20px;overflow:hidden}
.hmos-root *{box-sizing:border-box}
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
.hmos-status-dot{width:7px;height:7px;border-radius:50%;background:var(--dsw-alias-state-idle-primary);flex:none}
.hmos-status-dot[data-online=true]{background:var(--dsw-alias-state-success-primary)}
.hmos-screen-wrap{flex:1;min-height:0;position:relative;display:flex;align-items:center;justify-content:center;overflow:hidden;background:var(--dsw-alias-bg-base)}
.hmos-frame{width:100%;height:100%;object-fit:contain;display:block;cursor:crosshair;touch-action:none;user-select:none}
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
.hmos-float-shell{position:fixed;z-index:900;display:flex;flex-direction:column;border:1px solid var(--dsw-alias-border-l2);border-radius:14px;overflow:hidden;background:var(--dsw-alias-bg-base);box-shadow:0 18px 60px rgba(0,0,0,.35)}
.hmos-float-shell .hmos-root{border-radius:13px}
.hmos-float-close{margin-left:2px}
.hmos-sim-header{min-height:44px;padding:6px 12px;display:flex;align-items:center;gap:8px;border-bottom:1px solid var(--dsw-alias-border-l1);background:var(--dsw-alias-bg-layer-1);flex:none}
.hmos-sim-header[data-drag=true]{cursor:move;user-select:none}
.hmos-sim-header[data-drag=true] button,.hmos-sim-header[data-drag=true] select,.hmos-sim-header[data-drag=true] input{cursor:auto;user-select:auto}
.hmos-sim-name{font-size:12px;font-weight:600;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:180px}
.hmos-sim-flex{flex:1}
.hmos-sim-select{height:28px;max-width:180px;min-width:120px;padding:0 24px 0 8px;border:1px solid var(--dsw-alias-border-l2);border-radius:7px;background:var(--dsw-alias-bg-base);color:var(--dsw-alias-label-primary);font:inherit;font-size:11px;outline:none}
.hmos-sim-body{flex:1;min-height:0;display:flex;position:relative}
.hmos-sim-stage{flex:1;min-width:0;min-height:0;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:14px;padding:18px;background:radial-gradient(ellipse at 50% -10%,var(--dsw-alias-bg-layer-1),var(--dsw-alias-bg-layer-2) 72%)}
.hmos-sim-stage .hmos-screen-wrap,.hmos-sim-stage .hmos-sim-frame{flex:none;position:relative;box-sizing:border-box;border:10px solid #1a1a1e;border-radius:38px;background:#000;box-shadow:0 0 0 1px rgba(255,255,255,.10),0 20px 50px rgba(0,0,0,.45);overflow:hidden}
.hmos-sim-stage .hmos-screen-wrap::before{content:'';position:absolute;top:12px;left:50%;transform:translateX(-50%);width:72px;height:19px;border-radius:12px;background:#000;z-index:3;pointer-events:none;box-shadow:0 0 0 1px rgba(255,255,255,.05)}
.hmos-sim-stage .hmos-screen-wrap::after{content:'';position:absolute;bottom:9px;left:50%;transform:translateX(-50%);width:92px;height:4px;border-radius:4px;background:rgba(255,255,255,.55);z-index:3;pointer-events:none}
.hmos-sim-stage .hmos-controls{width:min(100%,420px);flex:none;padding:10px 12px;border:1px solid var(--dsw-alias-border-l1);border-radius:16px;background:var(--dsw-alias-bg-layer-1);box-shadow:0 8px 24px rgba(0,0,0,.18)}
.hmos-sim-stage .hmos-control-line .hmos-btn{min-width:0;padding:0 7px;height:30px;font-size:11px}
.hmos-sim-stage .hmos-control-caption{margin-bottom:6px}
.hmos-sim-stage .hmos-input-line{margin-top:7px}
.hmos-sim-stage .hmos-stream-status{margin-top:5px}
.hmos-sim-stage .hmos-sim-frame{padding:24px;gap:8px}
.hmos-sim-drawer{width:290px;flex:none;display:flex;flex-direction:column;min-height:0;border-right:1px solid var(--dsw-alias-border-l1);background:var(--dsw-alias-bg-layer-1);box-shadow:10px 0 30px rgba(0,0,0,.25);z-index:2}
.hmos-sim-drawer .hmos-details{max-height:170px}
.hmos-resize{position:absolute;z-index:5;touch-action:none}
.hmos-resize-n,.hmos-resize-s{left:12px;right:12px;height:8px;cursor:ns-resize}
.hmos-resize-n{top:-4px}.hmos-resize-s{bottom:-4px}
.hmos-resize-e,.hmos-resize-w{top:12px;bottom:12px;width:8px;cursor:ew-resize}
.hmos-resize-e{right:-4px}.hmos-resize-w{left:-4px}
.hmos-resize-nw,.hmos-resize-ne,.hmos-resize-sw,.hmos-resize-se{width:18px;height:18px}
.hmos-resize-nw{top:-6px;left:-6px;cursor:nwse-resize}
.hmos-resize-ne{top:-6px;right:-6px;cursor:nesw-resize}
.hmos-resize-sw{bottom:-6px;left:-6px;cursor:nesw-resize}
.hmos-resize-se{bottom:-6px;right:-6px;cursor:nwse-resize}
.hmos-launcher{height:100%;display:flex;align-items:center;justify-content:center;padding:32px}
.hmos-launcher-card{max-width:460px;padding:26px 28px;border:1px solid var(--dsw-alias-border-l1);border-radius:14px;background:var(--dsw-alias-bg-layer-1);text-align:center}
.hmos-launcher-title{font-size:18px;font-weight:600;margin-bottom:10px}
.hmos-launcher-copy{font-size:12px;line-height:20px;color:var(--dsw-alias-label-secondary);margin-bottom:18px}
.hmos-launcher-actions{display:flex;gap:10px;justify-content:center;flex-wrap:wrap}
@keyframes hmos-spin{to{transform:rotate(360deg)}}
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

    function DeviceScreen(props) {
      const { sn, t } = props;
      const imgRef = React.useRef(null);
      const wrapRef = React.useRef(null);
      const downRef = React.useRef(null);
      const [src, setSrc] = React.useState('');
      const [error, setError] = React.useState('');
      const [stats, setStats] = React.useState({ frames: 0, bytes: 0 });
      const [text, setText] = React.useState('');
      const [typing, setTyping] = React.useState(false);
      const [capturing, setCapturing] = React.useState(false);
      const [actionNotice, setActionNotice] = React.useState('');

      React.useEffect(() => {
        let disposed = false;
        let busy = false;
        let timer = null;
        async function poll() {
          if (disposed || busy) return;
          busy = true;
          try {
            const result = await hostRpc('frame:peek', { sn });
            if (disposed) return;
            if (result && result.ok && result.base64) {
              setSrc('data:' + (result.mediaType || 'image/jpeg') + ';base64,' + result.base64);
              setStats({ frames: result.frames || 0, bytes: result.bytes || 0 });
              setError(result.error || '');
              if (result.width && result.height && props.onAspect) props.onAspect(result.width + 'x' + result.height);
            } else if (result && result.error) {
              setError(result.error);
            }
          } catch (err) {
            if (!disposed) setError(errorText(err));
          } finally {
            busy = false;
          }
        }
        poll();
        timer = window.setInterval(poll, 700);
        return () => { disposed = true; if (timer) window.clearInterval(timer); };
      }, [sn]);

      function control(action, args) {
        return hostRpc('ctl:' + action, { sn, ...(args || {}) }).catch((err) => setActionNotice(errorText(err)));
      }
      function point(event) {
        const img = imgRef.current;
        if (!img) return null;
        const rect = img.getBoundingClientRect();
        const nw = img.naturalWidth || 1;
        const nh = img.naturalHeight || 1;
        if (!rect.width || !rect.height) return null;
        const scale = Math.min(rect.width / nw, rect.height / nh);
        const drawW = nw * scale;
        const drawH = nh * scale;
        const offX = (rect.width - drawW) / 2;
        const offY = (rect.height - drawH) / 2;
        const localX = event.clientX - rect.left;
        const localY = event.clientY - rect.top;
        if (localX < offX || localX > offX + drawW || localY < offY || localY > offY + drawH) return null;
        return {
          x: Math.max(0, Math.min(nw - 1, Math.round((localX - offX) * nw / drawW))),
          y: Math.max(0, Math.min(nh - 1, Math.round((localY - offY) * nh / drawH))),
        };
      }
      function onPointerDown(event) {
        if (event.button !== 0) return;
        const at = point(event);
        if (!at) return;
        event.preventDefault();
        downRef.current = { ...at, at: Date.now() };
      }
      function onPointerUp(event) {
        const start = downRef.current;
        downRef.current = null;
        if (!start) return;
        const end = point(event);
        if (!end) return;
        const moved = Math.abs(end.x - start.x) + Math.abs(end.y - start.y);
        if (moved > 24) {
          control('swipe', { fromX: start.x, fromY: start.y, toX: end.x, toY: end.y });
        } else {
          control('touch', { x: end.x, y: end.y, long: Date.now() - start.at > 550 });
        }
      }
      async function inputText() {
        const value = text.trim();
        if (!value || typing) return;
        setTyping(true);
        setActionNotice('');
        try { await control('input', { text: value }); setText(''); }
        catch (err) { setActionNotice(errorText(err)); }
        finally { setTyping(false); }
      }
      async function capture() {
        if (capturing) return;
        setCapturing(true);
        setActionNotice('');
        try {
          const result = await hostRpc('shot:capture', { sn });
          const link = document.createElement('a');
          link.href = 'data:' + (result.mediaType || 'image/jpeg') + ';base64,' + result.base64;
          link.download = 'harmony-' + sn.replace(/[^A-Za-z0-9_.-]+/g, '_') + '-' + Date.now() + '.jpeg';
          link.click();
          setActionNotice(t('shotSaved'));
        } catch (err) { setActionNotice(errorText(err)); }
        finally { setCapturing(false); }
      }

      const keys = [
        { name: 'back', label: t('back'), icon: 'back' },
        { name: 'home', label: t('home'), icon: 'home' },
        { name: 'power', label: t('power') },
      ];
      const statusText = error || actionNotice || t('frames', { frames: stats.frames, mb: (stats.bytes / 1048576).toFixed(1) });

      return h(React.Fragment, null,
        h('div', { className: 'hmos-screen-wrap', ref: wrapRef, style: props.frameStyle },
          src ? h('img', {
            ref: imgRef, className: 'hmos-frame', src, alt: t('live'), draggable: false,
            onPointerDown, onPointerUp, onPointerCancel: () => { downRef.current = null; },
          }) : h('div', { className: 'hmos-screen-overlay' }, h('div', null, t('screenWait')), h('div', null, t('screenSwipe'))),
          error ? h('div', { className: 'hmos-screen-overlay' }, error) : null),
        h('div', { className: 'hmos-controls', ref: props.controlsRef },
          h('div', { className: 'hmos-control-caption' }, h('span', null, t('controls')), h('span', null, t('touchHint'))),
          h('div', { className: 'hmos-control-line' },
            keys.map((key) => h('button', { key: key.name, className: 'hmos-btn', onClick: () => control('key', { name: key.name }) }, key.icon ? h(Icon, { name: key.icon, size: 14 }) : null, key.label)),
            h('button', { className: 'hmos-btn', disabled: capturing, onClick: capture }, h(Icon, { name: 'camera', size: 14 }), capturing ? t('shotSaving') : t('screenshot'))),
          h('div', { className: 'hmos-input-line' },
            h('input', {
              className: 'hmos-text-input', value: text, maxLength: 2000, placeholder: t('inputPlaceholder'),
              'aria-label': t('inputLabel'), onChange: (event) => setText(event.target.value),
              onKeyDown: (event) => { if (event.key === 'Enter' && !event.nativeEvent.isComposing) inputText(); },
            }),
            h('button', { className: 'hmos-btn hmos-btn-primary', disabled: !text.trim() || typing, onClick: inputText }, h(Icon, { name: 'send', size: 14 }), typing ? t('loading') : t('send'))),
          h('div', { className: 'hmos-stream-status', 'data-error': !!(error || (actionNotice && actionNotice !== t('shotSaved'))) }, statusText)));
    }

    const remembered = { selectedSn: '', sessions: {} };

    function Workbench(props) {
      const t = props.t;
      const [devices, setDevices] = React.useState([]);
      const [selectedSn, setSelectedSn] = React.useState(remembered.selectedSn || '');
      const [devicesLoading, setDevicesLoading] = React.useState(true);
      const [mirrorAvailable, setMirrorAvailable] = React.useState(true);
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
      const [appsOpen, setAppsOpen] = React.useState(false);
      const [frame, setFrame] = React.useState({ w: 260, h: 564 });
      const [aspect, setAspect] = React.useState(19.5 / 9);
      const stageRef = React.useRef(null);
      const controlsRef = React.useRef(null);
      React.useEffect(() => {
        const stage = stageRef.current;
        if (!stage) return;
        function measure() {
          const sr = stage.getBoundingClientRect();
          const controls = controlsRef.current && controlsRef.current.getBoundingClientRect();
          const chrome = (controls ? controls.height : 96) + 30;
          const availableH = Math.max(240, sr.height - chrome);
          const availableW = Math.max(180, sr.width - 32);
          const ratio = aspect;
          const h = Math.min(availableH, availableW * ratio);
          const w = h / ratio;
          setFrame({ w: Math.round(w), h: Math.round(h) });
        }
        measure();
        if (typeof ResizeObserver !== 'undefined') {
          const observer = new ResizeObserver(measure);
          observer.observe(stage);
          return () => observer.disconnect();
        }
        window.addEventListener('resize', measure);
        return () => window.removeEventListener('resize', measure);
      }, [aspect]);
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
        let mirrorResult = null;
        let envResult = null;
        let hostFailure = '';
        try {
          hostResult = await hostRpc('devices:list', {});
        } catch (err) {
          hostFailure = errorText(err);
        }
        try {
          [mirrorResult, envResult] = await Promise.all([
            hostRpc('mirror:devices', {}),
            hostRpc('mirror:env', {}),
          ]);
          if (mountedRef.current) {
            setMirrorAvailable(!!(envResult && envResult.ok && envResult.hdc && envResult.hdc.available));
          }
        } catch {
          if (mountedRef.current) setMirrorAvailable(false);
        }
        if (!mountedRef.current) return;
        const mirrorDevices = {};
        for (const device of (mirrorResult && mirrorResult.devices) || []) mirrorDevices[device.sn] = device;
        let merged;
        if (hostResult && Array.isArray(hostResult.devices)) {
          merged = hostResult.devices.map((device) => {
            const mirror = mirrorDevices[device.sn] || {};
            return {
              ...mirror, ...device,
              streaming: !!mirror.streaming,
              port: mirror.port,
              scale: mirror.scale,
              frameRate: mirror.frameRate,
              wireless: !!mirror.wireless,
              name: device.name || device.sn,
            };
          });
        } else {
          merged = Object.values(mirrorDevices);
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
          const result = await hostRpc('device:connect', { sn: selectedSn });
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
          await hostRpc('device:disconnect', { sn: selectedSn });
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
      const frameStyle = frame ? { width: frame.w + 'px', height: frame.h + 'px' } : undefined;

      const appDrawer = h(React.Fragment, null,
        h('div', { className: 'hmos-apps-toolbar' },
          h('div', { className: 'hmos-section-line' },
            h('span', { className: 'hmos-section-title' }, appFilter === 'all' ? t('allApps') : t('userApps')),
            h('button', { className: 'hmos-icon-btn', title: t('hideApps'), 'aria-label': t('hideApps'), onClick: () => setAppsOpen(false) }, h(Icon, { name: 'close', size: 14 }))),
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
            h('button', { className: 'hmos-btn hmos-btn-primary hmos-details-action', disabled: !!busyApp, onClick: () => launchApp(appDetails.bundleName, appDetails.label) }, h(Icon, { name: 'play', size: 13 }), busyApp === appDetails.bundleName ? t('launching') : t('launch'))) : null));

      return h('div', { className: 'hmos-root' },
        h('style', null, CSS),
        h('header', { className: 'hmos-sim-header', 'data-drag': !!props.floating, ...(props.dragHandleProps || {}) },
          h('span', { className: 'hmos-status-dot', 'data-online': !!selectedDevice }),
          h('span', { className: 'hmos-sim-name' }, selectedDevice ? (selectedDevice.name || selectedDevice.model || selectedDevice.sn) : t('noDevice')),
          h('span', { className: 'hmos-sim-flex' }),
          h('select', {
            className: 'hmos-sim-select',
            value: selectedSn,
            disabled: !devices.length || devicesLoading,
            title: t('selectDevice'),
            'aria-label': t('selectDevice'),
            onChange: (event) => { setSelectedSn(event.target.value); setNotice(''); setError(''); },
          }, devices.length ? devices.map((device) => h('option', { key: device.sn, value: device.sn }, deviceLabel(device))) : h('option', { value: '' }, t('noDevice'))),
          h('button', { className: 'hmos-icon-btn', title: t('apps'), 'aria-label': t('apps'), 'data-active': appsOpen, onClick: () => setAppsOpen((value) => !value) }, h(Icon, { name: 'apps', size: 15 })),
          h('button', { className: 'hmos-icon-btn', title: t('refresh'), 'aria-label': t('refresh'), disabled: devicesLoading, onClick: refreshDevices }, devicesLoading ? h(Spinner) : h(Icon, { name: 'refresh', size: 14 })),
          props.floating && props.onReset ? h('button', { className: 'hmos-icon-btn', title: t('resetPosition'), 'aria-label': t('resetPosition'), onClick: props.onReset }, h(Icon, { name: 'refresh', size: 15 })) : null,
          props.floating && props.onClose ? h('button', { className: 'hmos-icon-btn', title: t('closeWindow'), 'aria-label': t('closeWindow'), onClick: props.onClose }, h(Icon, { name: 'close', size: 16 })) : null),
        notice ? h(Notice, { t, onClose: () => setNotice('') }, notice) : null,
        error ? h(Notice, { t, error: true, onClose: () => setError('') }, error) : null,
        h('div', { className: 'hmos-sim-body' },
          h('div', { className: 'hmos-sim-stage', ref: stageRef },
            !selectedDevice ? h('div', { className: 'hmos-empty hmos-sim-frame', style: frameStyle },
              h('div', { className: 'hmos-empty-art' }, h(Icon, { name: 'phone', size: 34 })),
              h('div', { className: 'hmos-empty-title' }, devicesLoading ? t('loading') : t('noDevice')),
              h('div', { className: 'hmos-empty-copy' }, t('noDeviceHint'))) :
              session ? h(DeviceScreen, { ...session, t, frameStyle, controlsRef, onAspect: (value) => { const parts = String(value || '').split('x').map(Number); if (parts.length === 2 && parts[0] > 0 && parts[1] > 0) setAspect(parts[1] / parts[0]); } }) :
                h('div', { className: 'hmos-empty hmos-sim-frame', style: frameStyle },
                  h('div', { className: 'hmos-empty-art' }, h(Icon, { name: 'phone', size: 34 })),
                  h('div', { className: 'hmos-empty-title' }, selectedDevice.name || selectedDevice.model || t('notMirroring')),
                  h('div', { className: 'hmos-empty-model' }, [selectedDevice.model, selectedDevice.version, selectedDevice.sn].filter(Boolean).join(' · ')),
                  h('div', { className: 'hmos-empty-copy' }, mirrorAvailable ? t('connectHint') : t('coreMissing')),
                  h('button', { className: 'hmos-btn hmos-btn-primary', disabled: connecting || !mirrorAvailable, onClick: connectDisplay }, connecting ? h(Spinner) : h(Icon, { name: 'play', size: 13 }), connecting ? t('connecting') : t('connect')))),
          appsOpen ? h('aside', { className: 'hmos-sim-drawer' }, appDrawer) : null));
    }

    // Shared window state between the sidebar launcher and the overlay window.
    const windowState = { visible: false, pos: null, size: null, listeners: new Set() };
    function updateWindow(patch) {
      Object.assign(windowState, patch);
      for (const listener of windowState.listeners) listener();
    }
    function defaultSize() {
      const vw = typeof window !== 'undefined' ? window.innerWidth : 1280;
      const vh = typeof window !== 'undefined' ? window.innerHeight : 800;
      return { w: Math.max(360, Math.min(460, vw - 140)), h: Math.max(480, Math.min(720, vh - 100)) };
    }
    function defaultPosition() {
      const vw = typeof window !== 'undefined' ? window.innerWidth : 1280;
      const size = windowState.size || defaultSize();
      return { x: Math.max(72, Math.min(280, vw - size.w - 48)), y: 16 };
    }
    function resetWindow() {
      updateWindow({ size: defaultSize(), pos: null });
    }
    function useWindowState() {
      const [, force] = React.useReducer((value) => value + 1, 0);
      React.useEffect(() => {
        windowState.listeners.add(force);
        return () => windowState.listeners.delete(force);
      }, []);
      return windowState;
    }

    function FloatingWindow(props) {
      const state = useWindowState();
      const shellRef = React.useRef(null);
      const dragRef = React.useRef(null);
      const resizeRef = React.useRef(null);
      if (!state.visible) return null;
      const size = state.size || defaultSize();
      const position = state.pos || defaultPosition();

      function onDragDown(event) {
        if (event.button !== 0) return;
        if (event.target && event.target.closest && event.target.closest('button,select,input,a')) return;
        event.preventDefault();
        dragRef.current = { px: event.clientX, py: event.clientY, x: position.x, y: position.y };
        try { if (shellRef.current) shellRef.current.setPointerCapture(event.pointerId); } catch { /* optional */ }
      }
      function onResizeDown(event) {
        if (event.button !== 0) return;
        event.preventDefault();
        event.stopPropagation();
        resizeRef.current = {
          dir: event.currentTarget.getAttribute('data-dir') || '',
          px: event.clientX, py: event.clientY,
          x: position.x, y: position.y, w: size.w, h: size.h,
        };
        try { if (shellRef.current) shellRef.current.setPointerCapture(event.pointerId); } catch { /* optional */ }
      }
      function onPointerMove(event) {
        const vw = window.innerWidth;
        const vh = window.innerHeight;
        const drag = dragRef.current;
        if (drag) {
          const rect = shellRef.current && shellRef.current.getBoundingClientRect();
          const width = rect ? rect.width : size.w;
          const x = Math.max(72, Math.min(vw - Math.min(width, 180), drag.x + event.clientX - drag.px));
          const y = Math.max(8, Math.min(vh - 80, drag.y + event.clientY - drag.py));
          updateWindow({ pos: { x, y } });
          return;
        }
        const resize = resizeRef.current;
        if (!resize) return;
        const dx = event.clientX - resize.px;
        const dy = event.clientY - resize.py;
        let x = resize.x;
        let y = resize.y;
        let w = resize.w;
        let h = resize.h;
        if (resize.dir.indexOf('e') >= 0) w = resize.w + dx;
        if (resize.dir.indexOf('w') >= 0) { w = resize.w - dx; x = resize.x + dx; }
        if (resize.dir.indexOf('s') >= 0) h = resize.h + dy;
        if (resize.dir.indexOf('n') >= 0) { h = resize.h - dy; y = resize.y + dy; }
        w = Math.max(360, Math.min(w, vw - 80));
        h = Math.max(460, Math.min(h, vh - 60));
        x = Math.max(72, Math.min(x, vw - 120));
        y = Math.max(8, Math.min(y, vh - 80));
        if (x + w > vw - 8) w = vw - 8 - x;
        if (y + h > vh - 8) h = vh - 8 - y;
        updateWindow({ pos: { x, y }, size: { w, h } });
      }
      function onPointerUp(event) {
        dragRef.current = null;
        resizeRef.current = null;
        try { if (shellRef.current) shellRef.current.releasePointerCapture(event.pointerId); } catch { /* optional */ }
      }

      return h('div', {
        className: 'hmos-float-shell',
        ref: shellRef,
        style: { left: position.x + 'px', top: position.y + 'px', width: size.w + 'px', height: size.h + 'px' },
        onPointerMove,
        onPointerUp,
        onPointerCancel: onPointerUp,
      },
        h(Workbench, {
          t: props.t,
          floating: true,
          dragHandleProps: { onPointerDown: onDragDown },
          onClose: () => updateWindow({ visible: false }),
          onReset: resetWindow,
        }),
        ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w'].map((dir) => h('div', {
          key: dir,
          className: 'hmos-resize hmos-resize-' + dir,
          'data-dir': dir,
          onPointerDown: onResizeDown,
        })));
    }

    function Launcher(props) {
      const t = props.t;
      React.useEffect(() => {
        if (!windowState.visible) updateWindow({ visible: true });
      }, []);
      return h('div', { className: 'hmos-launcher' },
        h('div', { className: 'hmos-launcher-card' },
          h('style', null, CSS),
          h('div', { className: 'hmos-launcher-title' }, t('launcherTitle')),
          h('div', { className: 'hmos-launcher-copy' }, t('launcherCopy')),
          h('div', { className: 'hmos-launcher-actions' },
            h('button', { className: 'hmos-btn hmos-btn-primary', onClick: () => updateWindow({ visible: true }) }, t('openWindow')),
            h('button', { className: 'hmos-btn', onClick: () => { if (props.layout) props.layout.selectPanel('conversation'); } }, t('backToChat')))));
    }

    return {
      inject: ['slots', 'locale', 'layout'],
      apply(ctx) {
        ctx.effect(() => ctx.locale.register(NS, { zh, en }), 'harmony-workbench: dictionaries');
        const t = ctx.locale.bind(NS);
        ctx.slots.inject('sidebar.panellist', () => ctx.slots.register({
          name: 'sidebar.panellist',
          id: PANEL_ID,
          order: 20,
          label: () => t('panel'),
        }, PanelIcon));
        ctx.slots.inject('shell.overlay', () => ctx.slots.register({
          name: 'shell.overlay',
          id: MIRROR_NS,
          order: 30,
        }, () => h(FloatingWindow, { t })));
        ctx.slots.inject('main', () => ctx.slots.register({
          name: 'main',
          key: PANEL_ID,
        }, () => h(Launcher, { t, layout: ctx.layout })));
      },
    };
  },
});
