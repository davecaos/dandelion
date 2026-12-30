import { useEffect, useRef } from "react";
import lottie from "lottie-web/build/player/lottie_light";
import animationData from "./assets/dandelion-loading.json";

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
    <div className="splash" ref={container} role="status" aria-label="Loading" />
  );
}

export default Splash;
