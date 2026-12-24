// A titled block of the detail panel: a heading row (title left, optional aside right) and its content.
import { useId, type ReactNode } from "react";
import styles from "./Section.module.css";

export interface SectionProps {
  title: string;
  /** Right-aligned content of the heading row (a caption). */
  aside?: ReactNode;
  children: ReactNode;
}

export function Section({ title, aside, children }: SectionProps) {
  const id = useId();
  return (
    <section className={styles.section} aria-labelledby={id}>
      <div className={styles.head}>
        <h3 id={id} className={styles.title}>
          {title}
        </h3>
        {aside}
      </div>
      {children}
    </section>
  );
}
