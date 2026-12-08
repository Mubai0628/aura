import { usePeerInbox } from '../agent-team/peer/usePeerInbox';
import { NumberRow } from '../ui/NumberRow';
import { SwitchRow } from '../ui/SettingRow';
import { Tile } from '../ui/SettingsPage';

/** How much sessions may hand each other, and whether the user looks at each delivery first. */
export function PeerTile({ coreReady }: { coreReady: boolean }) {
  const settings = usePeerInbox(null, coreReady, 'settings');
  if (!settings.supported) return null;
  const budget = settings.value?.budget_default;
  const policy = settings.value?.review_policy;
  const disabled = !coreReady || settings.busy;
  return (
    <Tile name="同级协作">
      <NumberRow
        disabled={disabled}
        hint="一次新协作最多投递多少次"
        max={1024}
        min={1}
        name="新协作额度"
        unit="次"
        value={budget?.limit}
        onSave={(limit) =>
          budget
            ? settings.change({ kind: 'set_default', expected_revision: budget.revision, limit })
            : Promise.resolve(false)
        }
      />
      <SwitchRow
        checked={policy?.required}
        disabled={disabled}
        name="新投递先由我确认"
        onChange={(required) => {
          if (policy)
            void settings.change({
              kind: 'set_review',
              expected_revision: policy.revision,
              required,
            });
        }}
      />
      {settings.error ? (
        <p role="alert">
          {settings.error}
          <button className="button" type="button" onClick={() => void settings.refresh()}>
            重新读取
          </button>
        </p>
      ) : null}
    </Tile>
  );
}
