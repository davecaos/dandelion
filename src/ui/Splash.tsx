import lottie from "lottie-web/build/player/lottie_light";
import { useEffect, useRef } from "react";
import animationData from "../assets/dandelion-loading.json";

interface Props {
  /** Whether the dandelion fades out, which leaves only the background. */
  fading: boolean;
  onFaded: () => void;
}

function Splash({ fading, onFaded }: Props) {
  const container = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const animation = lottie.loadAnimation({
      container: container.current!,
      renderer: "svg",
      animationData,
      rendererSettings: { preserveAspectRatio: "xMidYMax slice" },
    });
    return () => animation.destroy();
  }, []);

  return (
    <div
      className="fixed inset-0 bg-linear-to-b/srgb from-dusk to-dawn"
      role="status"
      aria-label="Loading"
    >
      <div
        className={fading ? "size-full animate-fade-out" : "size-full"}
        ref={container}
        onAnimationEnd={onFaded}
      />
    </div>
  );
}

export default Splash;
