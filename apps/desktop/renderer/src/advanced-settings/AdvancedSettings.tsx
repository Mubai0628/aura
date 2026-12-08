import { BrowserSettings } from '../browser-settings/BrowserSettings';
import { ComputerSettings } from '../computer-settings/ComputerSettings';
import { SettingsPage } from '../ui/SettingsPage';

/** 设置 → 高级功能: the browsers Aura uses and how it operates the programs on this computer. */
export function AdvancedSettings({ coreReady }: { coreReady: boolean }) {
  return (
    <SettingsPage title="高级功能">
      <BrowserSettings coreReady={coreReady} />
      <ComputerSettings coreReady={coreReady} />
    </SettingsPage>
  );
}
