import { useEffect, useRef, useState, type MouseEvent } from "react";
import { toast } from "sonner";
import { openDictionaryImageSource, searchDictionaryImages } from "@/lib/api";
import type { DictionaryImage } from "@/types";
import type { ReaderImage } from "../reader-types";

export function LookupImages({ query, onOpenImage }: {
  query: string;
  onOpenImage: (image: ReaderImage) => void;
}) {
  const [images, setImages] = useState<DictionaryImage[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [broken, setBroken] = useState<string[]>([]);
  const sectionRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    let active = true;
    const section = sectionRef.current;
    if (!section) return;
    const observer = new IntersectionObserver((entries) => {
      if (!active || !entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      void searchDictionaryImages(query).then(
        (result) => { if (active) setImages(result); },
        () => { if (active) setFailed(true); },
      );
    }, { root: section.closest(".lookup-dialog") });
    observer.observe(section);
    return () => { active = false; observer.disconnect(); };
  }, [query]);

  const visible = images?.filter((image) => !broken.includes(image.thumbnail_url));
  const openSource = (event: MouseEvent<HTMLAnchorElement>, url: string) => {
    event.preventDefault();
    void openDictionaryImageSource(url).catch(() => toast.error("Unable to open image attribution."));
  };
  if (failed || (images && !visible?.length)) return null;
  return (
    <section ref={sectionRef} className="lookup-images" aria-label="Images" aria-busy={!images}>
      {visible?.map((image) => (
        <figure key={image.source_url}>
          <button type="button" aria-label={`Enlarge ${image.title}`} onClick={() => onOpenImage({ src: image.thumbnail_url, alt: image.title })}>
            <img src={image.thumbnail_url} alt={image.title} loading="lazy" decoding="async" referrerPolicy="no-referrer" onError={() => setBroken((current) => [...current, image.thumbnail_url])} />
          </button>
          <figcaption className="sr-only focus-within:not-sr-only">
            <a href={image.source_url} onClick={(event) => openSource(event, image.source_url)}>{image.title}</a>
            <span>{image.creator}</span>
            {image.license_url ? <a href={image.license_url} onClick={(event) => openSource(event, image.license_url!)}>{image.license}</a> : <span>{image.license}</span>}
          </figcaption>
        </figure>
      ))}
    </section>
  );
}
