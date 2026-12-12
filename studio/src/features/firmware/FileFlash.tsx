// Flashing firmware files the user picks to the selected board, after reading their build ID and checking them against the board.
//
// For a firmware that is not in a published release. An RP2350 takes one ELF or UF2
// image over PICOBOOT (core/firmware/image). An ESP32 board takes a release's
// flash set: its manifest.toml with the bootloader, partition table and app
// image files it lists, written with esptool-js (core/firmware/esp-set).
// The files are read and checked before the Flash button turns on, so
// nothing is written for files that name another board or would reach the
// app slot.

import { FileUp } from "lucide-react";
import { type ChangeEvent, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { profileByName } from "../../core/boards";
import { type EspSet, EspSetError, checkEspSet, espSetRegions, readEspSet } from "../../core/firmware/esp-set";
import { FirmwareError, checkFirmware, firmwareRegions, readFirmware } from "../../core/firmware/image";
import type { FlashRegion, FlashRequest } from "../../core/device/types";
import { Button } from "../../ui/primitives";
import { flashFirmware, useFlash } from "../device";
import s from "./firmware.module.css";

/** A picked firmware, read and checked, ready to show and flash. */
interface Picked {
  name: string;
  error: string | null;
  /** Lines describing what was read. */
  facts: string[];
  /** Translated reasons not to flash it. */
  problems: string[];
  /** Set when the files could be read. */
  flash: { regions: FlashRegion[]; label: string; id: string; esp?: NonNullable<FlashRequest["firmware"]>["esp"] } | null;
}

const hex = (n: number) => `0x${n.toString(16)}`;

export function FileFlash({ profile }: { profile: string }) {
  const { t } = useTranslation();
  const input = useRef<HTMLInputElement>(null);
  const [picked, setPicked] = useState<Picked | null>(null);
  const [started, setStarted] = useState(false);
  const flash = useFlash();
  const board = profileByName(profile);
  const kind = board?.flasher === "picotool" ? "pico" : board?.flasher === "espflash" ? "esp" : null;

  const readPico = async (file: File): Promise<Picked> => {
    try {
      const image = readFirmware(new Uint8Array(await file.arrayBuffer()));
      const facts = [
        t("firmware:file.facts", { format: image.format.toUpperCase(), size: image.size, start: hex(image.start), end: hex(image.end) }),
        image.id ? t("firmware:file.build", { id: image.id, build: image.build ?? "?" }) : t("firmware:file.noBuild"),
      ];
      const problems = checkFirmware(image, board!).map((p) => t(`firmware:file.problem.${p.code}`, p.params));
      const id = image.id ?? "?";
      return { name: file.name, error: null, facts, problems, flash: { regions: firmwareRegions(image), label: `${image.build ?? "?"} (${id})`, id } };
    } catch (err) {
      const msg = err instanceof FirmwareError ? t(`firmware:file.error.${err.code}`, { detail: err.message }) : String(err);
      return { name: file.name, error: msg, facts: [], problems: [], flash: null };
    }
  };

  const readEsp = async (files: File[]): Promise<Picked> => {
    const name = files.map((f) => f.name).join(", ");
    try {
      const set: EspSet = await readEspSet(
        await Promise.all(files.map(async (f) => ({ name: f.name, bytes: new Uint8Array(await f.arrayBuffer()) }))),
        profile,
      );
      const facts = [
        t("firmware:file.espBuild", { id: set.id }),
        ...set.files.map((f) => t("firmware:file.espFile", { what: f.what, offset: hex(f.offset), size: f.bytes.length })),
      ];
      const problems = checkEspSet(set, board!).map((p) => t(`firmware:file.espProblem.${p.code}`, p.params ?? {}));
      return {
        name,
        error: null,
        facts,
        problems,
        flash: { regions: espSetRegions(set), label: set.id, id: set.id, esp: { flashSize: set.flashSize, revision: set.revision } },
      };
    } catch (err) {
      const msg = err instanceof EspSetError ? t(`firmware:file.espError.${err.code}`, err.params) : String(err);
      return { name, error: msg, facts: [], problems: [], flash: null };
    }
  };

  const onFiles = async (e: ChangeEvent<HTMLInputElement>) => {
    const files = [...(e.target.files ?? [])];
    e.target.value = "";
    if (files.length === 0 || !board || !kind) return;
    setStarted(false);
    setPicked(kind === "pico" ? await readPico(files[0]!) : await readEsp(files));
  };

  const ready = !!picked?.flash && picked.problems.length === 0 && !!kind;
  const busy = flash.status === "flashing" || flash.status === "building";

  return (
    <section className={s.section}>
      <div className={s.sectionHead}>
        <span className={s.sectionTitle}>{t("firmware:file.title")}</span>
      </div>
      {!kind ? (
        <p className={s.muted}>{t("firmware:file.noFlasher", { board: profile })}</p>
      ) : (
        <>
          <p className={s.muted}>{t(kind === "pico" ? "firmware:file.hint" : "firmware:file.espHint")}</p>
          <input ref={input} type="file" hidden multiple={kind === "esp"} onChange={(e) => void onFiles(e)} />
          <div className={s.actions}>
            <Button onClick={() => input.current?.click()} disabled={busy}>
              <FileUp size={13} />
              {t(kind === "pico" ? "firmware:file.choose" : "firmware:file.espChoose")}
            </Button>
          </div>
        </>
      )}
      {picked && (
        <div className={s.card}>
          <div className={s.line}>
            <span className={s.title}>{picked.name}</span>
          </div>
          {picked.error && <p className={s.error}>{picked.error}</p>}
          {picked.facts.map((f) => (
            <div key={f} className={s.facts}>
              {f}
            </div>
          ))}
          {picked.problems.map((p) => (
            <p key={p} className={s.error}>
              {p}
            </p>
          ))}
          {picked.flash && (
            <>
              <div className={s.actions}>
                <Button
                  variant="primary"
                  disabled={!ready || busy}
                  onClick={() => {
                    const f = picked.flash!;
                    setStarted(true);
                    void flashFirmware(profile, f.regions, f.label, f.esp);
                  }}
                >
                  {t("firmware:file.flash")}
                </Button>
              </div>
              {started && flash.status === "flashing" && flash.progress && (
                <p className={s.muted}>{t(`firmware:file.stage.${flash.progress.stage}`, { percent: Math.round(flash.progress.fraction * 100) })}</p>
              )}
              {started && flash.status === "done" && <p className={s.muted}>{t("firmware:file.done", { id: picked.flash.id })}</p>}
              {started && flash.status === "failed" && <p className={s.error}>{flash.error}</p>}
            </>
          )}
        </div>
      )}
    </section>
  );
}
