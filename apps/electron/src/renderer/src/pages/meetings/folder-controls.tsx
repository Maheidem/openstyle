import {
  createMeetingFolderSchema,
  type FolderColor,
  folderColorSchema,
  type MeetingListItem,
} from "@openstyle/validations";
import { Button } from "@renderer/components/ui/button";
import { Input } from "@renderer/components/ui/input";
import { cn } from "@renderer/lib/utils";
import {
  Check,
  ChevronDown,
  ChevronRight,
  FileText,
  Folder,
  FolderInput,
  FolderPlus,
  Inbox,
  LockKeyhole,
  MoreHorizontal,
  Pencil,
  Trash2,
  X,
} from "lucide-react";
import { ContextMenu, DropdownMenu } from "radix-ui";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useMeetingFolders } from "./folders-data";
import {
  type FolderMoveTarget,
  folderErrorKey,
  folderMoveTargets,
  folderTreeOrder,
  type MeetingFolder,
} from "./folders-model";

// Desaturated editorial palette mapped from FolderColor schema keys
// (zero red, zero bright blue — never competes with Coral/Blue fences).
const FOLDER_COLORS: Record<FolderColor, { icon: string; swatch: string }> = {
  red: { icon: "text-[var(--folder-plum)]", swatch: "bg-[var(--folder-plum)]" },
  orange: {
    icon: "text-[var(--folder-ochre)]",
    swatch: "bg-[var(--folder-ochre)]",
  },
  amber: {
    icon: "text-[var(--folder-sand)]",
    swatch: "bg-[var(--folder-sand)]",
  },
  green: {
    icon: "text-[var(--folder-sage)]",
    swatch: "bg-[var(--folder-sage)]",
  },
  teal: {
    icon: "text-[var(--folder-sage)]",
    swatch: "bg-[var(--folder-sage)]",
  },
  blue: {
    icon: "text-[var(--folder-slate)]",
    swatch: "bg-[var(--folder-slate)]",
  },
  violet: {
    icon: "text-[var(--folder-plum)]",
    swatch: "bg-[var(--folder-plum)]",
  },
  pink: {
    icon: "text-[var(--folder-sand)]",
    swatch: "bg-[var(--folder-sand)]",
  },
};

export function FolderIcon({
  color,
  className,
}: {
  color?: FolderColor | null;
  className?: string;
}) {
  return (
    <Folder
      data-color={color ?? undefined}
      className={cn(
        color
          ? `${FOLDER_COLORS[color].icon} fill-current/30`
          : "text-muted-foreground",
        className,
      )}
    />
  );
}

const menuClass =
  "bg-popover text-popover-foreground border-border z-50 max-h-[min(420px,70vh)] min-w-60 max-w-72 overflow-y-auto rounded-lg border p-1 shadow-(--shadow-card)";
const itemClass =
  "focus:bg-accent flex cursor-default items-center gap-2 rounded-md px-2 py-1.5 text-[12.5px] outline-none data-disabled:opacity-50 [&>svg]:size-3.5 [&>svg]:shrink-0 [&>svg:where(:not([data-color]))]:text-muted-foreground";

export function FolderNameInput({
  initialName = "",
  onSave,
  onCancel,
}: {
  initialName?: string;
  onSave: (name: string) => Promise<void>;
  onCancel: () => void;
}) {
  const { t } = useTranslation();
  const [name, setName] = useState(initialName);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const ref = useRef<HTMLInputElement>(null);
  const hintId = useId();
  const saving = useRef(false);
  useEffect(() => {
    ref.current?.focus();
    ref.current?.select();
  }, []);
  const save = async () => {
    if (saving.current) return;
    const valid = createMeetingFolderSchema.safeParse({ name });
    if (!valid.success) {
      // A folder path joins the names with "/", so a name cannot hold it.
      setError(
        t(
          name.includes("/")
            ? "meetings.folders.nameSlash"
            : "meetings.folders.nameInvalid",
        ),
      );
      return;
    }
    saving.current = true;
    setBusy(true);
    setError(null);
    try {
      await onSave(valid.data.name);
    } catch (err) {
      setError(t(folderErrorKey(err)));
    } finally {
      saving.current = false;
      setBusy(false);
    }
  };
  return (
    <div className="min-w-0 flex-1 py-1">
      <div className="flex items-center gap-1">
        <Input
          ref={ref}
          value={name}
          disabled={busy}
          aria-label={t("meetings.folders.name")}
          aria-invalid={Boolean(error)}
          aria-describedby={hintId}
          className="h-7 min-w-0 text-[12.5px]"
          maxLength={60}
          onChange={(event) => setName(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.nativeEvent.isComposing) {
              event.preventDefault();
              void save();
            }
            if (event.key === "Escape" && !busy) {
              event.preventDefault();
              onCancel();
            }
          }}
        />
        <Button
          variant="ghost"
          size="icon-xs"
          disabled={busy}
          onClick={() => void save()}
          aria-label={t("meetings.save")}
        >
          <Check />
        </Button>
        <Button
          variant="ghost"
          size="icon-xs"
          disabled={busy}
          onClick={onCancel}
          aria-label={t("meetings.cancel")}
        >
          <X />
        </Button>
      </div>
      <p
        id={hintId}
        role={error ? "alert" : undefined}
        className={cn(
          "mt-1 text-[10.5px]",
          error ? "text-destructive" : "text-muted-foreground",
        )}
      >
        {error ?? t("meetings.folders.nameHint")}
      </p>
    </div>
  );
}

export function FolderMenu({
  folder,
  folders,
  onRename,
  onDescription,
  onNewChild,
  onMoveFolder,
  onDelete,
}: {
  folder: MeetingFolder;
  folders: MeetingFolder[];
  onRename: () => void;
  onDescription: () => void;
  /** Open the name input for a new child folder (top-level folders only). */
  onNewChild: () => void;
  /** Move the folder under a top-level folder, or to the top level (null). */
  onMoveFolder: (parentId: string | null) => void;
  onDelete: () => void;
}) {
  const { t } = useTranslation();
  const { update } = useMeetingFolders(false);
  const setColor = (color: FolderColor | null) =>
    void update(folder.id, { color }).catch(() => {});
  const focusElsewhere = useRef(false);
  const act = (action: () => void) => {
    focusElsewhere.current = true;
    action();
  };
  const hasChildren = (folder.child_count ?? 0) > 0;
  const locked = folder.meeting_count > 0 || hasChildren;
  const targets = folderMoveTargets(folders, folder);
  return (
    <DropdownMenu.Root>
      <DropdownMenu.Trigger asChild>
        <Button
          variant="ghost"
          size="icon-xs"
          className="opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100 data-[state=open]:opacity-100"
          aria-label={t("meetings.folders.actions", { name: folder.name })}
        >
          <MoreHorizontal />
        </Button>
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          className={menuClass}
          align="end"
          sideOffset={4}
          onCloseAutoFocus={(event) => {
            if (focusElsewhere.current) {
              event.preventDefault();
              focusElsewhere.current = false;
            }
          }}
        >
          <DropdownMenu.Item
            className={itemClass}
            onSelect={() => act(onRename)}
          >
            <Pencil />
            {t("meetings.folders.rename")}
          </DropdownMenu.Item>
          <DropdownMenu.Item
            className={itemClass}
            onSelect={() => act(onDescription)}
          >
            <FileText />
            {t("meetings.folders.editDescription")}
          </DropdownMenu.Item>
          {!folder.parent_id && (
            <DropdownMenu.Item
              className={itemClass}
              onSelect={() => act(onNewChild)}
            >
              <FolderPlus />
              {t("meetings.folders.newSub")}
            </DropdownMenu.Item>
          )}
          {hasChildren ? (
            // A folder with children can only stay at the top level.
            <DropdownMenu.Item className={itemClass} disabled>
              <FolderInput />
              <span className="min-w-0 flex-1">
                <span className="block">
                  {t("meetings.folders.moveFolder")}
                </span>
                <span className="text-muted-foreground block text-[10.5px]">
                  {t("meetings.folders.hasSubFolders")}
                </span>
              </span>
              <ChevronRight className="ml-auto" />
            </DropdownMenu.Item>
          ) : (
            <DropdownMenu.Sub>
              <DropdownMenu.SubTrigger
                className={cn(itemClass, "data-[state=open]:bg-accent")}
              >
                <FolderInput />
                <span className="min-w-0 flex-1">
                  {t("meetings.folders.moveFolder")}
                </span>
                <ChevronRight className="ml-auto" />
              </DropdownMenu.SubTrigger>
              <DropdownMenu.Portal>
                <DropdownMenu.SubContent
                  className={menuClass}
                  sideOffset={4}
                  alignOffset={-5}
                >
                  {targets.map((target, index) => (
                    <FolderMoveItem
                      key={target.parentId ?? "top"}
                      target={target}
                      separator={index === 1}
                      onMove={() => onMoveFolder(target.parentId)}
                    />
                  ))}
                </DropdownMenu.SubContent>
              </DropdownMenu.Portal>
            </DropdownMenu.Sub>
          )}
          <DropdownMenu.Label className="eyebrow px-2 pt-1.5 pb-1">
            {t("meetings.folders.color")}
          </DropdownMenu.Label>
          <div className="flex flex-wrap items-center gap-1 px-2 pb-1.5">
            <DropdownMenu.Item
              key="default"
              data-testid="folder-color-default"
              aria-label={t("meetings.folders.colorDefault")}
              title={t("meetings.folders.colorDefault")}
              aria-current={folder.color === null ? "true" : undefined}
              className="focus:ring-ring flex size-5 cursor-default items-center justify-center rounded-full border border-muted-foreground/50 bg-muted-foreground/25 transition-transform hover:scale-110 outline-none focus:ring-2 dark:bg-muted-foreground/35"
              onSelect={() => setColor(null)}
            >
              {folder.color === null && (
                <Check className="size-3 text-foreground" />
              )}
            </DropdownMenu.Item>
            {folderColorSchema.options.map((color) => (
              <DropdownMenu.Item
                key={color}
                aria-label={t(`meetings.folders.colors.${color}`)}
                title={t(`meetings.folders.colors.${color}`)}
                aria-current={folder.color === color ? "true" : undefined}
                className={cn(
                  "focus:ring-ring flex size-5 cursor-default items-center justify-center rounded-full transition-transform hover:scale-110 outline-none focus:ring-2",
                  FOLDER_COLORS[color].swatch,
                )}
                onSelect={() => setColor(folder.color === color ? null : color)}
              >
                {folder.color === color && (
                  <Check className="size-3 text-white" />
                )}
              </DropdownMenu.Item>
            ))}
          </div>
          <DropdownMenu.Separator className="bg-border my-1 h-px" />
          <DropdownMenu.Item
            className={cn(
              itemClass,
              locked
                ? "text-muted-foreground"
                : "text-destructive [&>svg:where(:not([data-color]))]:text-destructive",
            )}
            onSelect={() => act(onDelete)}
          >
            {locked ? <LockKeyhole /> : <Trash2 />}
            <span className="min-w-0">
              <span className="block">{t("meetings.folders.delete")}</span>
              {locked && (
                <span className="text-muted-foreground block text-[10.5px]">
                  {folder.meeting_count > 0
                    ? t("meetings.folders.deleteBlockedCount", {
                        count: folder.meeting_count,
                      })
                    : t("meetings.folders.hasSubFolders")}
                </span>
              )}
            </span>
          </DropdownMenu.Item>
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

/** One place of the "Move to…" submenu of a folder. */
function FolderMoveItem({
  target,
  separator,
  onMove,
}: {
  target: FolderMoveTarget;
  separator: boolean;
  onMove: () => void;
}) {
  const { t } = useTranslation();
  const note = target.nameTaken
    ? t("meetings.folders.nameTakenHere")
    : target.folder === null
      ? null
      : target.current
        ? t("meetings.folders.currentPlace")
        : t("meetings.folders.meetingCount", {
            count: target.folder.meeting_count,
          });
  return (
    <>
      {separator && <DropdownMenu.Separator className="bg-border my-1 h-px" />}
      <DropdownMenu.Item
        className={itemClass}
        disabled={target.current || target.nameTaken}
        onSelect={onMove}
      >
        <FolderIcon color={target.folder?.color} />
        <span className="min-w-0 flex-1 truncate">
          {target.folder?.name ?? t("meetings.folders.topLevel")}
          {note && (
            <span className="text-muted-foreground block text-[10.5px]">
              {note}
            </span>
          )}
        </span>
        {target.current && <Check />}
      </DropdownMenu.Item>
    </>
  );
}

function MoveItems({
  meeting,
  folders,
  onMove,
  context = false,
}: {
  meeting: Pick<MeetingListItem, "id" | "folder_id">;
  folders: MeetingFolder[];
  onMove: (folderId: string | null) => void;
  context?: boolean;
}) {
  const { t } = useTranslation();
  const Menu = context ? ContextMenu : DropdownMenu;
  return (
    <>
      <Menu.Label className="eyebrow px-2 py-1.5">
        {t("meetings.folders.moveTo")}
      </Menu.Label>
      {folderTreeOrder(folders).map(({ folder, depth }) => (
        <Menu.Item
          key={folder.id}
          // A child folder is one step in, under its parent.
          className={cn(itemClass, depth && "pl-[26px]")}
          disabled={meeting.folder_id === folder.id}
          onSelect={() => onMove(folder.id)}
        >
          <FolderIcon color={folder.color} />
          <span className="min-w-0 flex-1 truncate">
            {folder.name}
            <span className="text-muted-foreground block text-[10.5px]">
              {t("meetings.folders.meetingCount", {
                count: folder.meeting_count,
              })}
            </span>
          </span>
          {meeting.folder_id === folder.id && <Check />}
        </Menu.Item>
      ))}
      {folders.length === 0 && (
        <Menu.Label className="text-muted-foreground px-2 py-2 text-xs">
          {t("meetings.folders.noFolders")}
        </Menu.Label>
      )}
      {meeting.folder_id !== null && (
        <>
          <Menu.Separator className="bg-border my-1 h-px" />
          <Menu.Item className={itemClass} onSelect={() => onMove(null)}>
            <Inbox />
            {t("meetings.folders.remove")}
          </Menu.Item>
        </>
      )}
    </>
  );
}

export function MeetingFolderChip({
  meeting,
  folders,
  onMove,
}: {
  meeting: Pick<MeetingListItem, "id" | "folder_id">;
  folders: MeetingFolder[];
  onMove: (folderId: string | null) => void;
}) {
  const { t } = useTranslation();
  const folder = folders.find((f) => f.id === meeting.folder_id);
  return (
    <DropdownMenu.Root>
      <DropdownMenu.Trigger asChild>
        <Button
          variant="outline"
          size="xs"
          className={cn(
            "min-w-0 max-w-fit shrink grow basis-28 overflow-hidden",
            !meeting.folder_id && "border-dashed text-muted-foreground",
          )}
          aria-label={t("meetings.folders.moveTo")}
        >
          {meeting.folder_id ? <FolderIcon color={folder?.color} /> : <Inbox />}
          <span className="truncate">
            {folder?.name ??
              t(
                meeting.folder_id
                  ? "meetings.folders.title"
                  : "meetings.folders.addTo",
              )}
          </span>
          <ChevronDown />
        </Button>
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          className={menuClass}
          sideOffset={4}
          align="start"
        >
          <MoveItems meeting={meeting} folders={folders} onMove={onMove} />
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

export function MeetingContextMenu({
  meeting,
  folders,
  onOpen,
  onMove,
  children,
}: {
  meeting: MeetingListItem;
  folders: MeetingFolder[];
  onOpen: () => void;
  onMove: (folderId: string | null) => void;
  children: React.ReactNode;
}) {
  const { t } = useTranslation();
  return (
    <ContextMenu.Root>
      <ContextMenu.Trigger asChild>{children}</ContextMenu.Trigger>
      <ContextMenu.Portal>
        <ContextMenu.Content className={menuClass}>
          <ContextMenu.Item className={itemClass} onSelect={onOpen}>
            <FileText />
            {t("meetings.folders.open")}
          </ContextMenu.Item>
          <ContextMenu.Separator className="bg-border my-1 h-px" />
          <MoveItems
            meeting={meeting}
            folders={folders}
            onMove={onMove}
            context
          />
        </ContextMenu.Content>
      </ContextMenu.Portal>
    </ContextMenu.Root>
  );
}
