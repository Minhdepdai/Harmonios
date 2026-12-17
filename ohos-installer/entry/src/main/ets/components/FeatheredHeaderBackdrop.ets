/**
 * Crisp HarmonyOS 6 frosted header backdrop without offscreen `DST_IN` compositing.
 *
 * Uses native `BlurStyle.COMPONENT_THICK` strictly behind the header area and adds
 * a soft 14vp gradient scrim below it so scrolling content transitions smoothly
 * while keeping the header title and action buttons 100% razor-sharp.
 */
@Component
export struct FeatheredHeaderBackdrop {
  @Prop backdropHeight: number = 64;

  build() {
    Column() {
      Row()
        .width('100%')
        .height(Math.max(0, this.backdropHeight))
        .backgroundBlurStyle(BlurStyle.COMPONENT_THICK)
      Row()
        .width('100%')
        .height(14)
        .linearGradient({
          direction: GradientDirection.Bottom,
          colors: [
            [$r('app.color.header_tint'), 0.0],
            ['#00000000', 1.0]
          ]
        })
    }
    .width('100%')
    .hitTestBehavior(HitTestMode.None)
  }
}
