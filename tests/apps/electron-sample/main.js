// A one-window Electron app for the CDP rung of hangui (batch 10).
//
//   electron tests/apps/electron-sample
//   hangui launch --cdp -- <electron> tests/apps/electron-sample
//
// The window holds what scripts/e2e-cdp.sh drives: a menu bar with a popup
// that opens on mousedown (as VS Code's does), tabs, a check box, a
// disclosure button, a text field and a "Greet" button. Electron's own menu
// (GTK) is off: the page is the whole map.
const { app, BrowserWindow, Menu } = require('electron');
const path = require('path');

Menu.setApplicationMenu(null);
app.whenReady().then(() => {
  const win = new BrowserWindow({ width: 640, height: 480, title: 'hangui electron sample' });
  win.loadFile(path.join(__dirname, 'index.html'));
});
app.on('window-all-closed', () => app.quit());
