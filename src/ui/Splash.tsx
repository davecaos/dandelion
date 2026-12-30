import { useEffect, useRef } from "react";
import lottie from "lottie-web/build/player/lottie_light";
import animationData from "../assets/dandelion-loading.json";

function Splash() {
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
      className="fixed inset-0 bg-linear-to-b/srgb from-[#5b3f9e] to-[#ff8f6b]"
      ref={container}
      role="status"
      aria-label="Loading"
    />
  );
}

export default Splash;
