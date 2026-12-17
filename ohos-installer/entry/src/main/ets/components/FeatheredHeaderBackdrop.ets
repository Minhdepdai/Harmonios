/**
 * HarmonyOS 6 progressive feathered-blur header backdrop (inspired by qingye-reader's
 * HeaderBackdrop + Huawei Spatialization ScrollEffectType.GRADIENT_BLUR).
 *
 * Uses `backgroundEffect` for real-time frosted sampling and an offscreen `DST_IN`
 * linear gradient mask to feather the bottom 18vp seamlessly into the scrolling canvas
 * without affecting the crisp title and action controls layered above it.
 */
@Component
export struct FeatheredHeaderBackdrop {
  @Prop backdropHeight: number = 76;

  private gradientColors(): Array<[ResourceColor, number]> {
    const total = Math.max(1, this.backdropHeight);
    const feather = Math.min(total, 18);
    const stopStart = Math.max(0, (total - feather) / total);
    const stopMid = Math.max(stopStart, (total - feather * 0.45) / total);
    return [
      ['#FFFFFFFF', 0],
      ['#FFFFFFFF', stopStart],
      ['#88FFFFFF', stopMid],
      ['#00FFFFFF', 1]
    ];
  }

  build() {
    Row() {
      Row()
        .width('100%')
        .height('100%')
        .linearGradient({ direction: GradientDirection.Bottom, colors: this.gradientColors() })
        .blendMode(BlendMode.DST_IN, BlendApplyType.OFFSCREEN)
    }
    .width('100%')
    .height(Math.max(0, this.backdropHeight))
    .blendMode(BlendMode.SRC_OVER, BlendApplyType.OFFSCREEN)
    .backgroundEffect({
      radius: 32,
      saturation: 1.15,
      brightness: 1.0,
      color: $r('app.color.header_tint')
    })
    .hitTestBehavior(HitTestMode.None)
  }
}
